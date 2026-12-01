import { z } from 'zod';
import type { Request, Response } from 'express';
import { faults, validate } from '../../src/api/middleware/validate';
import { ValidationError } from '../../src/api/middleware/errorHandler';

const said = (schema: z.ZodType, input: unknown): string[] => {
  const result = schema.safeParse(input);
  return result.success ? [] : faults(result.error.issues, input);
};

// One text or several, as the match endpoint takes them
const either = z.union([
  z.object({ text: z.string().min(1), limit: z.number().int().min(1).optional() }),
  z.object({ texts: z.array(z.string().min(1)).min(1).max(3), limit: z.number().int().min(1).optional() }),
]);

describe('what is wrong with an input', () => {
  it('names each field and its fault', () => {
    const schema = z.object({ q: z.string().max(3), page: z.number() });
    expect(said(schema, { q: 'abcd', page: 'x' })).toEqual([expect.stringMatching(/^q: \S/), expect.stringMatching(/^page: \S/)]);
    expect(said(schema, { q: 'abc', page: 1 })).toEqual([]);
  });

  it('names the fault of the shape that was meant, when an input may take several shapes', () => {
    // One text with a bad limit: not "texts is missing"
    expect(said(either, { text: 'x', limit: 1.5 })).toEqual([expect.stringMatching(/^limit: \S/)]);
    // Too many texts: not "text is missing"
    expect(said(either, { texts: ['a', 'b', 'c', 'd'] })).toEqual([expect.stringMatching(/^texts: \S/)]);
    expect(said(either, { texts: ['a', ''] })).toEqual([expect.stringMatching(/^texts\.1: \S/)]);
    expect(said(either, { text: 5 })).toEqual([expect.stringMatching(/^text: \S/)]);
    // Both forms sent, both wrong: the one with fewer faults
    expect(said(either, { text: '', texts: ['', '', ''] })).toEqual([expect.stringMatching(/^text: \S/)]);
    expect(said(either, { text: '', limit: 0, texts: ['a'] })).toEqual([expect.stringMatching(/^limit: \S/)]);
  });

  it('keeps the fault whole when no shape is nearer than another', () => {
    for (const input of [{}, null, [], 'text']) expect(said(either, input)).toEqual([expect.stringMatching(/^: \S/)]);
  });

  it('says where a shape sits inside a larger input', () => {
    expect(said(z.object({ inner: either }), { inner: { text: 'x', limit: 1.5 } })).toEqual([expect.stringMatching(/^inner\.limit: \S/)]);
    expect(said(z.object({ inner: either }), { inner: { texts: ['a', 'b', 'c', 'd'] } })).toEqual([expect.stringMatching(/^inner\.texts: \S/)]);
    expect(said(z.object({ inner: either }), { inner: {} })).toEqual([expect.stringMatching(/^inner: \S/)]);
  });

  it('keeps the fault whole when the shapes say nothing of their own', () => {
    const byKind = z.discriminatedUnion('kind', [z.object({ kind: z.literal('a') }), z.object({ kind: z.literal('b') })]);
    expect(said(byKind, { kind: 'c' })).toEqual([expect.stringMatching(/^kind: \S/)]);
  });
});

describe('the validation middleware', () => {
  const run = (schema: Parameters<typeof validate>[0], req: Partial<Request>) => {
    let passed: unknown = 'not called';
    validate(schema)(req as Request, {} as Response, (err?: unknown) => { passed = err; });
    return passed;
  };

  it('puts the read values in place of what was sent', () => {
    const req = { body: { text: ' x ' }, query: { page: '2' }, params: { id: '7' } } as unknown as Request;
    const passed = run({
      body: z.object({ text: z.string().trim() }),
      query: z.object({ page: z.string().transform(Number) }),
      params: z.object({ id: z.string().transform(Number) }),
    }, req);
    expect(passed).toBeUndefined();
    expect(req.body).toEqual({ text: 'x' });
    expect(req.query).toEqual({ page: 2 });
    expect(req.params).toEqual({ id: 7 });
  });

  it('refuses with every fault in one message', () => {
    const passed = run({ body: z.object({ a: z.string(), b: z.number() }) }, { body: {} });
    expect(passed).toBeInstanceOf(ValidationError);
    expect((passed as ValidationError).statusCode).toBe(400);
    expect((passed as ValidationError).message).toMatch(/^a: .+, b: .+/);
  });

  it('refuses with the words of a schema that refuses by itself', () => {
    const schema = z.object({ limit: z.string().transform(() => { throw new Error('limit must be between 1 and 10'); }) });
    const passed = run({ query: schema }, { query: { limit: 'abc' } } as unknown as Request);
    expect(passed).toBeInstanceOf(ValidationError);
    expect((passed as ValidationError).message).toBe('limit must be between 1 and 10');
  });
});
