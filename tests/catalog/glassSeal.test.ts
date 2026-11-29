import { sealGlass } from '../../src/catalog/glassSeal';

const SIZE = 240;
type Colour = [number, number, number];
const WHITE: Colour = [255, 255, 255];
const GOLD: Colour = [190, 150, 100];
const LIQUID: Colour = [240, 225, 150];
const GLASS: Colour = [247, 247, 247];
const grey = (v: number): Colour => [v, v, v];
/** Clear glass as a photo shows it: light plays in it, so its grey is uneven. */
const glassy = (x: number) => grey(249 - (x % 40) * 0.6);

/** A white studio photo and the model's mask for it, drawn with rectangles (x1 and y1 are exclusive). */
function scene() {
  const rgba = Buffer.alloc(SIZE * SIZE * 4, 255);
  const matte = Buffer.alloc(SIZE * SIZE);
  const each = (x0: number, y0: number, x1: number, y1: number, fn: (p: number, x: number, y: number) => void) => {
    for (let y = y0; y < y1; y++) for (let x = x0; x < x1; x++) fn(y * SIZE + x, x, y);
  };
  const api = {
    rgba, matte,
    /** Paint the photo; `alpha` also sets the model's mask there. */
    paint(x0: number, y0: number, x1: number, y1: number, colour: Colour | ((x: number, y: number) => Colour), alpha?: number) {
      each(x0, y0, x1, y1, (p, x, y) => {
        const c = typeof colour === 'function' ? colour(x, y) : colour;
        rgba[p * 4] = c[0]; rgba[p * 4 + 1] = c[1]; rgba[p * 4 + 2] = c[2];
        if (alpha !== undefined) matte[p] = alpha;
      });
      return api;
    },
    /** Set the model's mask only. */
    mask(x0: number, y0: number, x1: number, y1: number, alpha: number) {
      each(x0, y0, x1, y1, (p) => { matte[p] = alpha; });
      return api;
    },
    /** JPEG noise all over the background, as in a photo that is not a clean studio shot. */
    noisy() {
      for (let p = 0; p < SIZE * SIZE; p++) {
        if (matte[p] || rgba[p * 4] !== 255 || rgba[p * 4 + 1] !== 255) continue;
        const v = 255 - ((p * 7 + ((p / SIZE) | 0) * 13) % 5);
        rgba[p * 4] = v; rgba[p * 4 + 1] = v; rgba[p * 4 + 2] = v;
      }
      return api;
    },
    run: () => sealGlass(matte, SIZE, SIZE, rgba),
  };
  return api;
}
const at = (mask: Buffer, x: number, y: number) => mask[y * SIZE + x];

/**
 * A bottle like the one this repair was written for: gold cap and label, and a heavy base
 * of slightly grey glass that runs to the bottom edge of the photo, darker towards its end.
 */
function bottleWithGlassBase() {
  return scene()
    .paint(100, 10, 140, 40, GOLD, 255)
    .paint(80, 40, 160, 140, GOLD, 255)
    .paint(80, 140, 160, 240, (_x, y) => (y < 230 ? GLASS : grey(247 - (y - 229) * 4)), 255)
    .paint(80, 140, 82, 240, grey(215), 255)
    .paint(158, 140, 160, 240, grey(215), 255);
}

/** A body of clear glass under a gold cap, with a window in it that the model left out. */
const clearBody = () => scene().paint(100, 10, 140, 40, GOLD, 255).paint(60, 40, 180, 220, grey(240), 255);
/** Two pillars of clear glass joined by a bar at the top: what lies between them is inside the product. */
const gate = () => scene()
  .paint(60, 40, 180, 50, grey(240), 255)
  .paint(60, 50, 70, 220, grey(240), 255)
  .paint(170, 50, 180, 220, grey(240), 255);

describe('sealGlass', () => {
  describe('pieces of glass the photo shows', () => {
    it('restores a piece of the base the model left out, up to the edge of the photo', () => {
      const out = bottleWithGlassBase().mask(105, 200, 135, 240, 0).run();
      expect(at(out, 120, 205)).toBe(255);
      expect(at(out, 120, 239)).toBe(255);
      expect(at(out, 106, 220)).toBe(255);
      // nothing else moves
      expect(at(out, 20, 220)).toBe(0);
      expect(at(out, 120, 100)).toBe(255);
    });

    it('needs a clean background to read a few grey levels as glass', () => {
      const out = bottleWithGlassBase().mask(105, 200, 135, 240, 0).noisy().run();
      expect(at(out, 120, 220)).toBe(0);
    });

    it('restores glass seen inside the product, and leaves a drop shadow seen through a gap', () => {
      const glass = clearBody().paint(100, 100, 140, 140, glassy, 0).run();
      expect(at(glass, 120, 120)).toBe(255);
      // a shadow drawn into the photo is one even grey
      const shadow = clearBody().paint(100, 100, 140, 140, grey(232), 0).run();
      expect(at(shadow, 120, 120)).toBe(0);
    });

    it('leaves a speck alone: too small to judge', () => {
      const out = clearBody().paint(100, 100, 106, 106, (x) => grey(x % 3 === 0 ? 225 : 245), 0).run();
      expect(at(out, 103, 103)).toBe(0);
    });

    it('wants clear glass around the piece: the same piece in a gold body stays out', () => {
      const out = scene().paint(60, 40, 180, 220, GOLD, 255).paint(100, 100, 140, 140, glassy, 0).run();
      expect(at(out, 120, 120)).toBe(0);
    });

    it('leaves alone what does not touch the product, even between its parts', () => {
      // glass with its own outline, standing free between the pillars
      const out = gate().paint(100, 100, 140, 140, grey(200), 0).paint(102, 102, 138, 138, glassy, 0).run();
      expect(at(out, 120, 120)).toBe(0);
    });

    it('leaves a shadow that fades into the background', () => {
      // under the bar, between the pillars: darkest at the bar, gone 40 px further down
      const out = gate().paint(70, 50, 170, 90, (_x, y) => grey(225 + Math.floor((y - 50) * 0.65)), 0).run();
      expect(at(out, 120, 60)).toBe(0);
      expect(at(out, 120, 85)).toBe(0);
    });

    it('leaves alone what lies in a hollow of the side or below the product, whatever it looks like', () => {
      const out = scene()
        .paint(60, 20, 180, 40, grey(240), 255) // wide cap
        .paint(110, 40, 130, 70, grey(240), 255) // neck
        .paint(60, 70, 180, 220, grey(240), 255) // body
        // next to the neck, under the cap: as glassy and as sharply outlined as glass, but
        // the product is on one side of it only
        .paint(80, 40, 110, 70, glassy, 0).paint(80, 40, 82, 70, grey(200), 0)
        // on the floor
        .paint(70, 220, 170, 232, glassy, 0).paint(70, 230, 170, 232, grey(200), 0)
        .run();
      expect(at(out, 95, 55)).toBe(0);
      expect(at(out, 120, 225)).toBe(0);
    });

    it('restores nothing where only a part of the missing glass is inside the product', () => {
      // glass runs on below the walls the model kept, too light to show a line where they
      // end: restoring the part between the walls would end in a straight cut
      const out = scene()
        .paint(60, 40, 180, 160, grey(240), 255)
        .paint(60, 160, 180, 220, (x) => grey(250 - (x % 6)), 0)
        .mask(60, 160, 66, 190, 255).mask(174, 160, 180, 190, 255)
        .run();
      expect(at(out, 120, 175)).toBe(0);
      expect(at(out, 120, 205)).toBe(0);
    });

    it('takes darker glass for glass only in the base, between the walls', () => {
      // a thick base bends the light into dark lines: a third of this glass is dark
      const lined = (x: number) => (x % 6 < 2 ? grey(150) : glassy(x));
      const base = scene()
        .paint(70, 60, 170, 180, LIQUID, 255)
        .paint(70, 180, 170, 220, grey(245), 255)
        .paint(76, 180, 164, 216, lined, 0)
        .run();
      expect(at(base, 120, 200)).toBe(255);
      const higher = clearBody().paint(100, 60, 140, 100, lined, 0).run();
      expect(at(higher, 120, 80)).toBe(0);
    });
  });

  describe('the inside of a base as white as the background', () => {
    /** Liquid above; below it a base with glass walls and a white inside that the model left out. */
    const base = (wallsTo = 220) => scene()
      .paint(70, 60, 170, 180, LIQUID, 255)
      .paint(70, 180, 170, 220, WHITE, 0)
      .paint(70, 180, 76, wallsTo, grey(245), 255)
      .paint(164, 180, 170, wallsTo, grey(245), 255);

    it('is restored with its floor when the photo closes it with an outline', () => {
      const out = base()
        .paint(76, 214, 164, 218, grey(245), 0)
        .paint(76, 218, 164, 220, grey(160), 0)
        .run();
      expect(at(out, 120, 200)).toBe(255);
      expect(at(out, 120, 216)).toBe(255);
      expect(at(out, 120, 219)).toBe(255);
      expect(at(out, 120, 225)).toBe(0);
    });

    it('is restored when the outline lies just below the walls the model kept', () => {
      const out = base(214).paint(70, 214, 170, 216, grey(160), 0).run();
      expect(at(out, 120, 200)).toBe(255);
    });

    it('is restored when the model kept the outline around it, on any background', () => {
      const out = base().paint(76, 216, 164, 220, grey(200), 255).noisy().run();
      expect(at(out, 120, 200)).toBe(255);
    });

    it('stays open when nothing in the photo closes it', () => {
      const out = base().run();
      expect(at(out, 120, 200)).toBe(0);
    });
  });

  describe('a plain surface the model gave up in the middle of', () => {
    const PALE = grey(253);
    /**
     * A bottle of pale liquid, outlined all round, with a bite out of its upper half that
     * reaches the top: the model's mask ends in the middle of the liquid, and where the
     * bite meets the background the photo still draws the bottle's outline.
     */
    const bitten = (outline: (y: number) => Colour = () => grey(200)) => scene()
      .paint(100, 10, 140, 40, GOLD, 255)
      .paint(60, 40, 180, 220, PALE, 255)
      .paint(60, 40, 64, 220, grey(200), 255).paint(176, 40, 180, 220, grey(200), 255)
      .paint(60, 216, 180, 220, grey(200), 255)
      .paint(60, 40, 180, 44, (_x, y) => outline(y), 255)
      .paint(140, 40, 174, 110, (_x, y) => (y < 44 ? outline(y) : PALE), 0);

    it('is restored up to the outline the photo closes it with', () => {
      const out = bitten().run();
      expect(at(out, 157, 75)).toBe(255);
      expect(at(out, 157, 41)).toBe(255);
      // nothing else moves
      expect(at(out, 157, 30)).toBe(0);
      expect(at(out, 30, 75)).toBe(0);
    });

    it('is told from a real gap by the edge the photo shows where the gap meets the product', () => {
      // the same bite, but the photo draws a line around it: an opening in the bottle
      const out = bitten()
        .paint(140, 44, 142, 110, grey(215), 255).paint(172, 44, 174, 110, grey(215), 255).paint(140, 108, 174, 110, grey(215), 255)
        .mask(142, 44, 172, 108, 0)
        .run();
      expect(at(out, 157, 75)).toBe(0);
    });

    it('needs most of nothing: a seam along a small part of its edge is not enough', () => {
      // a line on three of its four sides; only the wall side is plain
      const out = bitten()
        .paint(140, 44, 142, 110, grey(215), 255).paint(140, 108, 174, 110, grey(215), 255)
        .mask(142, 44, 174, 108, 0)
        .run();
      expect(at(out, 157, 75)).toBe(0);
    });

    it('is restored when a small photo draws the outline softly, a few pixels in', () => {
      const soft = (y: number) => (y < 42 ? grey(249) : grey(215));
      expect(at(bitten(soft).run(), 157, 75)).toBe(255);
    });

    it('stays open when nothing closes it towards the background', () => {
      const out = bitten(() => WHITE).run();
      expect(at(out, 157, 75)).toBe(0);
    });

    it('does not make the repair look further for an outline anywhere else', () => {
      // glass between two pillars, darker than it is, so the photo shows an edge all round;
      // it ends below in a line: judged as before, by the outline at its very edge
      const piece = (line: (y: number) => Colour) => scene()
        .paint(60, 40, 180, 50, grey(215), 255)
        .paint(60, 50, 70, 220, grey(215), 255)
        .paint(170, 50, 180, 220, grey(215), 255)
        .paint(70, 50, 170, 100, glassy, 0)
        .paint(70, 96, 170, 100, (_x, y) => line(y), 0);
      expect(at(piece(() => grey(215)).run(), 120, 70)).toBe(255);
      expect(at(piece((y) => (y < 98 ? grey(215) : grey(249))).run(), 120, 70)).toBe(0);
    });
  });

  describe('real gaps', () => {
    it('keeps a hollow stopper framed by clear glass: a wide hole high up', () => {
      const out = scene()
        .paint(100, 10, 140, 50, grey(245), 255)
        .paint(110, 20, 130, 40, WHITE, 0)
        .paint(60, 50, 180, 220, LIQUID, 255)
        .run();
      expect(at(out, 120, 30)).toBe(0);
    });

    it('keeps the opening of a clear-glass frame, though it ends in the base', () => {
      const frame = () => scene().paint(60, 20, 180, 230, grey(245), 255).paint(80, 40, 160, 215, WHITE, 0);
      expect(at(frame().run(), 120, 120)).toBe(0);
      expect(at(frame().run(), 120, 210)).toBe(0);
      expect(at(frame().noisy().run(), 120, 120)).toBe(0);
    });

    it('still fills a sliver between the glass outline and the body', () => {
      const out = scene()
        .paint(60, 40, 180, 220, grey(240), 255)
        .paint(64, 60, 70, 200, WHITE, 0)
        .run();
      expect(at(out, 67, 130)).toBe(255);
    });

    it('keeps a gap framed by metal, however thin', () => {
      const out = scene()
        .paint(60, 40, 180, 220, GOLD, 255)
        .paint(64, 60, 70, 200, WHITE, 0)
        .run();
      expect(at(out, 67, 130)).toBe(0);
    });
  });

  describe('the haze the model leaves around what it gave up on', () => {
    const hazy = () => bottleWithGlassBase()
      .mask(80, 130, 160, 240, 200) // the model fading out over the base and the label's last rows...
      .mask(105, 200, 135, 240, 0); // ...before it gives up

    it('is made opaque around a restored piece', () => {
      const out = hazy().run();
      expect(at(out, 120, 220)).toBe(255);
      expect(at(out, 95, 190)).toBe(255);
      expect(at(out, 145, 235)).toBe(255);
    });

    it('stays where it is the soft outer edge of the product, and where it is not clear glass', () => {
      const out = hazy().run();
      expect(at(out, 80, 190)).toBe(200);
      expect(at(out, 159, 190)).toBe(200);
      expect(at(out, 120, 135)).toBe(200);
    });

    it('stays when nothing was restored', () => {
      const out = bottleWithGlassBase().mask(80, 180, 160, 240, 200).run();
      expect(at(out, 120, 220)).toBe(200);
    });
  });

  it('never makes a pixel more transparent', () => {
    const s = bottleWithGlassBase().mask(90, 180, 150, 240, 200).mask(105, 200, 135, 240, 0);
    const before = Buffer.from(s.matte);
    const out = s.run();
    for (let p = 0; p < out.length; p++) expect(out[p]).toBeGreaterThanOrEqual(before[p]);
    expect(s.matte.equals(before)).toBe(true);
  });

  it('returns the mask untouched for a photo that is not a white studio shot', () => {
    const s = scene().paint(0, 0, SIZE, SIZE, grey(180)).paint(80, 40, 160, 220, GOLD, 255).mask(100, 100, 140, 140, 0);
    expect(s.run()).toBe(s.matte);
  });
});
