/** The one place a request leaves the process: what curl is started with. */
const execFile = jest.fn();
jest.mock('child_process', () => ({ execFile: (...args: unknown[]) => execFile(...args) }));
jest.mock('../../src/database/database', () => ({ __esModule: true, default: { getDb: () => { throw new Error('no database here'); } } }));

import { transport } from '../../src/catalog/upstream';

const answered = (stdout: string) => execFile.mockImplementation((_cmd: string, _args: string[], _options: unknown, done: (err: Error | null, stdout: string, stderr: string) => void) => done(null, stdout, ''));
const started = () => ({ command: execFile.mock.calls[0][0] as string, args: execFile.mock.calls[0][1] as string[] });

beforeEach(() => execFile.mockReset());

describe('a page request', () => {
  it('is one curl, https only, without redirects followed, and reads status and body', async () => {
    answered('<html>page</html>\n200 ');
    expect(await transport.get('https://source.example/a')).toEqual({ status: 200, body: '<html>page</html>', redirect: '' });
    const { command, args } = started();
    expect(command).toBe('curl');
    expect(args).toEqual(expect.arrayContaining(['--disable', '--globoff', '--proto', '=https']));
    expect(args).not.toContain('--location');
    expect(args[args.length - 1]).toBe('https://source.example/a');
    expect(args).not.toContain('--proxy');
  });

  it('goes through the proxy it is given, and through none otherwise', async () => {
    answered('page\n200 ');
    await transport.get('https://source.example/a', { proxy: 'http://100.64.0.9:13128' });
    const { args } = started();
    expect(args[args.indexOf('--proxy') + 1]).toBe('http://100.64.0.9:13128');
    // The proxy only carries the connection: the page is still asked for over https, by this curl
    expect(args).toEqual(expect.arrayContaining(['--proto', '=https']));
    expect(args[args.length - 1]).toBe('https://source.example/a');
  });

  it('gives up reaching the other end after ten seconds, or sooner when the whole request has less', async () => {
    answered('page\n200 ');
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
    answered('\n301 https://source.example/b');
    expect(await transport.get('https://source.example/a')).toEqual({ status: 301, body: '', redirect: 'https://source.example/b' });
    execFile.mockImplementation((_cmd: string, _args: string[], _options: unknown, done: (err: Error | null, stdout: string, stderr: string) => void) => done(Object.assign(new Error('Command failed'), { code: 7 }), '', 'curl: (7) Failed to connect to 100.64.0.9 port 13128'));
    await expect(transport.get('https://source.example/a', { proxy: 'http://100.64.0.9:13128' })).rejects.toThrow('curl: (7) Failed to connect');
  });
});
