/** The one place a request leaves the process: what curl is started with. */
const execFile = jest.fn();
jest.mock('child_process', () => ({ execFile: (...args: unknown[]) => execFile(...args) }));
jest.mock('../../src/database/database', () => ({ __esModule: true, default: { getDb: () => { throw new Error('no database here'); } } }));

import { transport, WayError } from '../../src/catalog/upstream';

type Done = (err: Error | null, stdout: string, stderr: string) => void;
/** The word this request's curl was told to start its last line with */
const markOf = (args: string[]) => args[args.indexOf('--write-out') + 1].slice(1).split(' ')[0];
/** What curl wrote: the page, then (when it got that far) its own last line, which starts with the request's mark */
const written = (args: string[], page: string, last: string | null) => (last === null ? page : `${page}\n${markOf(args)} ${last}`);
/** curl ending well: the page, and its last line (null: it wrote none) */
const answered = (page: string, last: string | null) => execFile.mockImplementation((_cmd: string, args: string[], _options: unknown, done: Done) => done(null, written(args, page, last), ''));
const started = () => ({ command: execFile.mock.calls[0][0] as string, args: execFile.mock.calls[0][1] as string[] });
/** curl ending with an error: its exit code, what it still wrote out, and its message */
const failed = (code: number | null, page: string, last: string | null, stderr: string) => execFile.mockImplementation((_cmd: string, args: string[], _options: unknown, done: Done) => done(Object.assign(new Error('Command failed'), { code }), written(args, page, last), stderr));

beforeEach(() => execFile.mockReset());

describe('a page request', () => {
  it('is one curl, https only, without redirects followed, and reads status and body', async () => {
    answered('<html>page</html>', '200 000 ');
    expect(await transport.get('https://source.example/a')).toEqual({ status: 200, body: '<html>page</html>', redirect: '' });
    const { command, args } = started();
    expect(command).toBe('curl');
    expect(args).toEqual(expect.arrayContaining(['--disable', '--globoff', '--proto', '=https']));
    expect(args).not.toContain('--location');
    expect(args[args.length - 1]).toBe('https://source.example/a');
    expect(args).not.toContain('--proxy');
  });

  it('goes through the proxy it is given, and through none otherwise', async () => {
    answered('page', '200 200 ');
    await transport.get('https://source.example/a', { proxy: 'http://100.64.0.9:13128' });
    const { args } = started();
    expect(args[args.indexOf('--proxy') + 1]).toBe('http://100.64.0.9:13128');
    // The proxy only carries the connection: the page is still asked for over https, by this curl
    expect(args).toEqual(expect.arrayContaining(['--proto', '=https']));
    expect(args[args.length - 1]).toBe('https://source.example/a');
  });

  it('gives up reaching the other end after ten seconds, or sooner when the whole request has less', async () => {
    answered('page', '200 200 ');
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
    answered('', '301 000 https://source.example/b');
    expect(await transport.get('https://source.example/a')).toEqual({ status: 301, body: '', redirect: 'https://source.example/b' });
    failed(7, '', '000 000 ', 'curl: (7) Failed to connect to source.example port 443');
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
      failed(code, '', `000 ${tunnel} `, message);
      const error = await transport.get('https://source.example/a', via).catch((err: Error) => err);
      expect(error).toBeInstanceOf(WayError);
      expect((error as Error).message).toContain(message.slice(0, 40));
    }
    // The connection to the source stood (the proxy answered 200): the same words are now the page's failure
    for (const [code, message] of [[35, 'curl: (35) Recv failure: Connection reset by peer'], [28, 'curl: (28) Connection timed out after 3003 milliseconds'], [63, 'curl: (63) Exceeded the maximum allowed file size']] as Array<[number, string]>) {
      failed(code, '', '000 200 ', message);
      const error = await transport.get('https://source.example/a', via).catch((err: Error) => err);
      expect(error).not.toBeInstanceOf(WayError);
      expect((error as Error).message).toContain(message.slice(0, 30));
    }
    // Without a proxy there is no way to fail but the request's own; and when curl said nothing at all, nothing is concluded
    failed(7, '', '000 000 ', 'curl: (7) Failed to connect to source.example port 443');
    expect(await transport.get('https://source.example/a').catch((err: Error) => err)).not.toBeInstanceOf(WayError);
    failed(null, '', null, '');
    expect(await transport.get('https://source.example/a', via).catch((err: Error) => err)).not.toBeInstanceOf(WayError);
    // ...nor from a page cut off before curl could write its last line (stopped from outside: too large, or out
    // of time), whatever the piece of the page ends in: only a line with this request's mark is curl's
    for (const cutOff of ['<html>\n  <div class="x">', '<html>\n<div>404 000 ', 'x\n000  ', '<html>\n12 000 ', '<html>\n000 000 ', 'page\n200 403 ', 'page\n0123456789abcdef 000 000 ']) {
      failed(null, cutOff, null, '');
      const error = await transport.get('https://source.example/a', via).catch((err: Error) => err);
      expect(error).toBeInstanceOf(Error);
      expect(error).not.toBeInstanceOf(WayError);
    }
  });

  it('takes a page up to the size the request allows, counted unpacked, and says when one is larger', async () => {
    const MB = 1024 * 1024;
    answered('page', '200 000 ');
    await transport.get('https://source.example/a');
    await transport.get('https://source.example/a', { maxBytes: 48 * MB });
    const [usual, large] = execFile.mock.calls as Array<[string, string[], { maxBuffer: number }]>;
    expect(usual[1][usual[1].indexOf('--max-filesize') + 1]).toBe(String(6 * MB));
    // curl counts the packed bytes that arrive; the page it writes out is held to the limit by the buffer
    expect(usual[2].maxBuffer).toBeGreaterThanOrEqual(6 * MB);
    expect(usual[2].maxBuffer).toBeLessThan(7 * MB);
    expect(large[1][large[1].indexOf('--max-filesize') + 1]).toBe(String(48 * MB));
    expect(large[2].maxBuffer).toBeGreaterThanOrEqual(48 * MB);
    expect(large[2].maxBuffer).toBeLessThan(49 * MB);
    // Node stops curl when the page outgrows the buffer: curl itself says nothing, and the page is cut off
    execFile.mockImplementation((_cmd: string, _args: string[], _options: unknown, done: Done) =>
      done(Object.assign(new Error('stdout maxBuffer length exceeded'), { code: 'ERR_CHILD_PROCESS_STDIO_MAXBUFFER' }), '<html>\n<div class="card">', ''));
    await expect(transport.get('https://source.example/a', { maxBytes: 48 * MB })).rejects.toThrow('request failed: the page is larger than 48 MB');
    await expect(transport.get('https://source.example/a')).rejects.toThrow('request failed: the page is larger than 6 MB');
  });

  it('marks its last line with a word made for the one request', async () => {
    answered('page', '200 000 ');
    await transport.get('https://source.example/a');
    await transport.get('https://source.example/a');
    const marks = execFile.mock.calls.map((call) => markOf(call[1] as string[]));
    expect(marks[0]).toMatch(/^[0-9a-f]{16}$/);
    expect(marks[1]).toMatch(/^[0-9a-f]{16}$/);
    expect(marks[0]).not.toBe(marks[1]);
    // A page that itself holds a line like curl's, in the middle, is read whole
    answered('<html>\n200 000 \n</html>', '200 000 ');
    expect((await transport.get('https://source.example/a')).body).toBe('<html>\n200 000 \n</html>');
  });

  it('is a failure when curl ends well without saying a status', async () => {
    answered('<html>page</html>', null);
    await expect(transport.get('https://source.example/a')).rejects.toThrow('without a status');
    answered('<html>page</html>', '200');
    await expect(transport.get('https://source.example/a')).rejects.toThrow('without a status');
    // A page that ends in what looks like curl's line is not curl's line
    answered('<html>page</html>\n200 000 ', null);
    await expect(transport.get('https://source.example/a')).rejects.toThrow('without a status');
    // A redirect's target is read whole
    answered('', '302 200 https://source.example/b?c=d%20e');
    expect(await transport.get('https://source.example/a', { proxy: 'http://100.64.0.9:13128' })).toEqual({ status: 302, body: '', redirect: 'https://source.example/b?c=d%20e' });
  });
});
