/**
 * Child process that runs the background-removal model and the glass repair of its mask.
 * Kept separate (and at the lowest CPU priority) so neither ever slows down API requests,
 * and so a model crash or memory spike only takes this worker down.
 */
import { matte } from './imageAi';
import { sealGlass } from './glassSeal';

/** A mask for `image` from the model, or (with `mask` and `rgba`) the glass repair of a mask. */
interface Request { rid: number; width: number; height: number; image?: Uint8Array; mask?: Uint8Array; rgba?: Uint8Array }

process.on('message', async (msg: Request) => {
  try {
    const mask = msg.mask && msg.rgba
      ? sealGlass(Buffer.from(msg.mask), msg.width, msg.height, Buffer.from(msg.rgba))
      : await matte(Buffer.from(msg.image!), msg.width, msg.height);
    process.send?.({ rid: msg.rid, mask });
  } catch (err) {
    process.send?.({ rid: msg.rid, mask: null, error: (err as Error).message });
  }
});
