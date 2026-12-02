/** The one place a request leaves the process: what curl is started with. */
const execFile = jest.fn();
jest.mock('child_process', () => ({ execFile: (...args: unknown[]) => execFile(...args) }));
jest.mock('../../src/database/database', () => ({ __esModule: true, default: { getDb: () => { throw new Error('no database here'); } } }));

import { transport, WayError } from '../../src/catalog/upstream';

const answered = (stdout: string) => execFile.mockImplementation((_cmd: string, _args: string[], _options: unknown, done: (err: Error | null, stdout: string, stderr: string) => void) => done(null, stdout, ''));
const started = () => ({ command: execFile.mock.calls[0][0] as string, args: execFile.mock.calls[0][1] as string[] });
/** curl ending with an error: its exit code, what it still wrote out, and its message */
const failed = (code: number | null, stdout: string, stderr: string) => execFile.mockImplementation((_cmd: string, _args: string[], _options: unknown, done: (err: Error | null, stdout: string, stderr: string) => void) => done(Object.assign(new Error('Command failed'), { code }), stdout, stderr));

beforeEach(() => execFile.mockReset());

describe('a page request', () => {
  it('is one curl, https only, without redirects followed, and reads status and body', async () => {
    answered('<html>page</html>\n200 000 ');
    expect(await transport.get('https://source.example/a')).toEqual({ status: 200, body: '<html>page</html>', redirect: '' });
    const { command, args } = started();
    expect(command).toBe('curl');
    expect(args).toEqual(expect.arrayContaining(['--disable', '--globoff', '--proto', '=https']));
    expect(args).not.toContain('--location');
    expect(args[args.length - 1]).toBe('https://source.example/a');
    expect(args).not.toContain('--proxy');
  });

  it('goes through the proxy it is given, and through none otherwise', async () => {
    answered('page\n200 200 ');
    await transport.get('https://source.example/a', { proxy: 'http://100.64.0.9:13128' });
    const { args } = started();
    expect(args[args.indexOf('--proxy') + 1]).toBe('http://100.64.0.9:13128');
    // The proxy only carries the connection: the page is still asked for over https, by this curl
    expect(args).toEqual(expect.arrayContaining(['--proto', '=https']));
    expect(args[args.length - 1]).toBe('https://source.example/a');
  });

  it('gives up reaching the other end after ten seconds, or sooner when the whole request has less', async () => {
    answered('page\n200 200 ');
    await transport.get('https://source.example/a');
    const usual = started().args;
    expect(usual[usual.indexOf('--connect-timeout') + 1]).toBe('10');
    expect(usual[usual.indexOf('--max-time') + 1]).toBe('25');
    execFile.mockClear();
    await transport.get('https://source.example/a', { timeoutSeconds: 4 });
    const short = started().args;
    expect(short[short.indexOf('--connect-timeout') + 1]).toBe('4');
  });

  it('hands on a redirect\'s target instead of following it, and says why curl failed', async () => {
    answered('\n301 000 https://source.example/b');
    expect(await transport.get('https://source.example/a')).toEqual({ status: 301, body: '', redirect: 'https://source.example/b' });
    failed(7, '\n000 000 ', 'curl: (7) Failed to connect to source.example port 443');
    await expect(transport.get('https://source.example/a')).rejects.toThrow('curl: (7) Failed to connect');
  });

  it('through a proxy, a failure before the source is reached is the way\'s, told by the proxy\'s answer to CONNECT and not by curl\'s words', async () => {
    const via = { proxy: 'http://100.64.0.9:13128' };
    // As curl 8.14 reports each (2 December 2026): the proxy closed, not found, silent, resetting, refusing
    for (const [code, tunnel, message] of [
      [7, '000', 'curl: (7) Failed to connect to 100.64.0.9 port 13128 after 0 ms: Could not connect to server'],
      [5, '000', 'curl: (5) Could not resolve proxy: no-such-proxy.invalid'],
      [28, '000', 'curl: (28) Connection timed out after 3002 milliseconds'],
      [56, '000', 'curl: (56) Recv failure: Connection reset by peer'],
      [56, '403', 'curl: (56) CONNECT tunnel failed, response 403'],
    ] as Array<[number, string, string]>) {
      failed(code, `\n000 ${tunnel} `, message);
      const error = await transport.get('https://source.example/a', via).catch((err: Error) => err);
      expect(error).toBeInstanceOf(WayError);
      expect((error as Error).message).toContain(message.slice(0, 40));
    }
    // The connection to the source stood (the proxy answered 200): the same words are now the page's failure
    for (const [code, message] of [[35, 'curl: (35) Recv failure: Connection reset by peer'], [28, 'curl: (28) Connection timed out after 3003 milliseconds'], [63, 'curl: (63) Exceeded the maximum allowed file size']] as Array<[number, string]>) {
      failed(code, '\n000 200 ', message);
      const error = await transport.get('https://source.example/a', via).catch((err: Error) => err);
      expect(error).not.toBeInstanceOf(WayError);
      expect((error as Error).message).toContain(message.slice(0, 30));
    }
    // Without a proxy there is no way to fail but the request's own; and when curl said nothing at all, nothing is concluded
    failed(7, '\n000 000 ', 'curl: (7) Failed to connect to source.example port 443');
    expect(await transport.get('https://source.example/a').catch((err: Error) => err)).not.toBeInstanceOf(WayError);
    failed(null, '', '');
    expect(await transport.get('https://source.example/a', via).catch((err: Error) => err)).not.toBeInstanceOf(WayError);
    // ...nor from a page cut off before curl could write its last line (stopped from outside: too large, or out of time)
    for (const cutOff of ['<html>\n  <div class="x">', '<html>\n<div>404 000 ', 'x\n000  ', '<html>\n12 000 ']) {
      failed(null, cutOff, '');
      const error = await transport.get('https://source.example/a', via).catch((err: Error) => err);
      expect(error).toBeInstanceOf(Error);
      expect(error).not.toBeInstanceOf(WayError);
    }
  });

  it('is a failure when curl ends well without saying a status', async () => {
    answered('<html>page</html>');
    await expect(transport.get('https://source.example/a')).rejects.toThrow('without a status');
    answered('<html>page</html>\n200');
    await expect(transport.get('https://source.example/a')).rejects.toThrow('without a status');
    // A redirect's target is read whole
    answered('\n302 200 https://source.example/b?c=d%20e');
    expect(await transport.get('https://source.example/a', { proxy: 'http://100.64.0.9:13128' })).toEqual({ status: 302, body: '', redirect: 'https://source.example/b?c=d%20e' });
  });
});
