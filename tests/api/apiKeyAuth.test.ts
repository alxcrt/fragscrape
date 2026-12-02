import type { Request, Response } from 'express';

describe('apiKeyAuth', () => {
  const original = process.env.API_KEYS;
  const KEY = 'test-key-0123456789abcdef';

  afterEach(() => {
    process.env.API_KEYS = original;
    jest.resetModules();
  });

  async function load(keys: string | undefined) {
    if (keys === undefined) delete process.env.API_KEYS;
    else process.env.API_KEYS = keys;
    jest.resetModules();
    return (await import('../../src/api/middleware/apiKeyAuth')).apiKeyAuth;
  }

  function req(headers: Record<string, string>) {
    const lower = Object.fromEntries(Object.entries(headers).map(([k, v]) => [k.toLowerCase(), v]));
    return { get: (name: string) => lower[name.toLowerCase()] } as unknown as Request;
  }

  function res() {
    const r = { status: jest.fn(), json: jest.fn(), setHeader: jest.fn() };
    r.status.mockReturnValue(r);
    r.json.mockReturnValue(r);
    return r as unknown as Response;
  }

  it('is open when no keys are configured', async () => {
    const auth = await load(undefined);
    const next = jest.fn();
    auth(req({}), res(), next);
    expect(next).toHaveBeenCalled();
  });

  it('rejects a missing key with 401', async () => {
    const auth = await load(KEY);
    const next = jest.fn();
    const r = res();
    auth(req({}), r, next);
    expect(next).not.toHaveBeenCalled();
    expect(r.status).toHaveBeenCalledWith(401);
  });

  it('rejects a wrong key', async () => {
    const auth = await load(KEY);
    const next = jest.fn();
    const r = res();
    auth(req({ 'X-API-Key': 'wrong-key-0123456789abcdef' }), r, next);
    expect(next).not.toHaveBeenCalled();
    expect(r.status).toHaveBeenCalledWith(401);
  });

  it('accepts X-API-Key', async () => {
    const auth = await load(KEY);
    const next = jest.fn();
    auth(req({ 'X-API-Key': KEY }), res(), next);
    expect(next).toHaveBeenCalled();
  });

  it('accepts Authorization: Bearer and any of several keys', async () => {
    const auth = await load(`other-key-0123456789abcdef, ${KEY}`);
    const next = jest.fn();
    auth(req({ Authorization: `Bearer ${KEY}` }), res(), next);
    expect(next).toHaveBeenCalled();
  });
});
