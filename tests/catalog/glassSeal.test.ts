import { sealGlass } from '../../src/catalog/glassSeal';

const SIZE = 240;
type Colour = [number, number, number];
const WHITE: Colour = [255, 255, 255];
const GOLD: Colour = [190, 150, 100];
const LIQUID: Colour = [240, 225, 150];
const GLASS: Colour = [247, 247, 247];
const grey = (v: number): Colour => [v, v, v];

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

    it('makes the haze the model left around the piece opaque, but not the soft outer edge', () => {
      const out = bottleWithGlassBase()
        .mask(90, 180, 150, 240, 200) // the model fading out over the base...
        .mask(105, 200, 135, 240, 0) // ...before it gives up
        .mask(100, 10, 140, 11, 200) // the top edge of the cap, soft as every outer edge is
        .run();
      expect(at(out, 120, 220)).toBe(255);
      expect(at(out, 95, 190)).toBe(255);
      expect(at(out, 145, 235)).toBe(255);
      expect(at(out, 120, 10)).toBe(200);
    });

    it('needs a clean background to read a few grey levels as glass', () => {
      const s = bottleWithGlassBase().mask(105, 200, 135, 240, 0);
      // JPEG noise all over the background
      for (let p = 0; p < SIZE * SIZE; p++) {
        if (s.matte[p] || s.rgba[p * 4] !== 255) continue;
        const v = 255 - ((p * 7 + ((p / SIZE) | 0) * 13) % 5);
        s.rgba[p * 4] = v; s.rgba[p * 4 + 1] = v; s.rgba[p * 4 + 2] = v;
      }
      expect(at(s.run(), 120, 220)).toBe(0);
    });

    it('restores glass seen inside the product, and leaves a drop shadow seen through a gap', () => {
      const body = () => scene().paint(100, 10, 140, 40, GOLD, 255).paint(60, 40, 180, 220, grey(240), 255);
      // light plays in glass: its grey is uneven
      const glass = body().paint(100, 100, 140, 140, (x) => grey(249 - Math.floor((x - 100) * 0.6)), 0).run();
      expect(at(glass, 120, 120)).toBe(255);
      // a shadow drawn into the photo is one even grey
      const shadow = body().paint(100, 100, 140, 140, grey(232), 0).run();
      expect(at(shadow, 120, 120)).toBe(0);
    });

    it('leaves shadows alone: in a hollow next to the neck, and on the floor', () => {
      const out = scene()
        .paint(60, 20, 180, 40, GOLD, 255) // wide cap
        .paint(110, 40, 130, 60, grey(240), 255) // neck
        .paint(60, 60, 180, 220, grey(240), 255) // body
        .paint(70, 42, 108, 58, (x) => grey(250 - Math.floor((x - 70) * 0.5)), 0) // shadow under the cap
        .paint(70, 221, 170, 232, (_x, y) => grey(228 + (y - 221) * 2), 0) // shadow on the floor
        .run();
      expect(at(out, 90, 50)).toBe(0);
      expect(at(out, 120, 226)).toBe(0);
    });
  });

  describe('the inside of a base as white as the background', () => {
    /** Liquid above; below it a base with glass walls, a white inside, a grey floor and a dark outline. */
    const base = () => scene()
      .paint(70, 60, 170, 180, LIQUID, 255)
      .paint(70, 180, 170, 220, WHITE, 0)
      .paint(70, 180, 76, 220, grey(245), 255)
      .paint(164, 180, 170, 220, grey(245), 255);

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

    it('is restored when the model kept the outline around it', () => {
      const out = base().paint(76, 216, 164, 220, grey(200), 255).run();
      expect(at(out, 120, 200)).toBe(255);
    });

    it('stays open when nothing in the photo closes it', () => {
      const out = base().run();
      expect(at(out, 120, 200)).toBe(0);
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

  it('returns the mask untouched for a photo that is not a white studio shot', () => {
    const s = scene().paint(0, 0, SIZE, SIZE, grey(180)).paint(80, 40, 160, 220, GOLD, 255).mask(100, 100, 140, 140, 0);
    expect(s.run()).toBe(s.matte);
  });
});
