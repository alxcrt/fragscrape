import type { Response } from 'express';
import { sendSuccess } from '../../src/utils/apiResponse';

const fake = () => {
  const sent: { status?: number; body?: Record<string, unknown> } = {};
  const res = { status: (code: number) => { sent.status = code; return res; }, json: (body: Record<string, unknown>) => { sent.body = body; return res; } };
  return { res: res as unknown as Response, sent };
};

describe('a successful answer', () => {
  it('is the data alone when everything could be looked up', () => {
    const { res, sent } = fake();
    sendSuccess(res, [1, 2]);
    expect(sent.status).toBe(200);
    expect(sent.body).toMatchObject({ success: true, data: [1, 2] });
    expect(sent.body).not.toHaveProperty('incomplete');
  });

  it('says so when it may lack entries, and when to ask again', () => {
    const { res, sent } = fake();
    sendSuccess(res, [], 200, { incomplete: true, retryAfter: 30 });
    expect(sent.body).toMatchObject({ success: true, data: [], incomplete: true, retryAfter: 30 });
  });
});
