import { exec, execFile, execFileSync, spawnSync } from 'child_process';
import http from 'http';
import https from 'https';
import type { AddressInfo } from 'net';
import { promisify } from 'util';
import { failIfNetworkWasTried } from './noNetwork';

// Names under .invalid never resolve: were the guard to let one through, no machine would be reached
describe('a test that reaches for the network', () => {
  it('gets no child process that is handed an address elsewhere, and fails with that address', () => {
    expect(() => execFile('curl', ['--silent', '--proxy', 'http://way.invalid:8080', 'https://shop.invalid/page'], () => undefined)).toThrow('shop.invalid');
    expect(failIfNetworkWasTried).toThrow('curl http://way.invalid:8080 https://shop.invalid/page');
    expect(() => spawnSync('curl', ['https://shop.invalid/'])).toThrow();
    expect(() => exec("curl 'https://shop.invalid/list'")).toThrow();
    expect(failIfNetworkWasTried).toThrow('curl https://shop.invalid/, curl https://shop.invalid/list');
  });

  it('gets none through promisify either', () => {
    expect(() => promisify(execFile)('curl', ['https://shop.invalid/page'])).toThrow();
    expect(failIfNetworkWasTried).toThrow('curl https://shop.invalid/page');
  });

  it('gets no connection from fetch, and fails with the host', async () => {
    await expect(fetch('https://shop.invalid/page')).rejects.toThrow();
    expect(failIfNetworkWasTried).toThrow('a connection to shop.invalid:443');
  });

  it('gets no connection from https.request, and fails with the host', () => {
    expect(() => https.request({ host: 'shop.invalid', port: 443, path: '/page' })).toThrow('shop.invalid:443');
    expect(failIfNetworkWasTried).toThrow('a connection to shop.invalid:443');
  });

  it('fails once: the next test starts clean', () => {
    expect(failIfNetworkWasTried).not.toThrow();
  });
});

describe('a test that stays on this machine', () => {
  let server: http.Server;
  let base: string;
  beforeAll(async () => {
    server = http.createServer((_req, res) => res.end('here')).listen(0, '127.0.0.1');
    await new Promise((resolve) => server.once('listening', resolve));
    base = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
  });
  afterAll(() => new Promise((resolve) => server.close(resolve)));

  it('reaches a server of its own', async () => {
    expect(await (await fetch(base)).text()).toBe('here');
    expect(failIfNetworkWasTried).not.toThrow();
  });

  it('starts a child process, also one that is handed an address here', () => {
    expect(execFileSync(process.execPath, ['-p', 'process.argv[1]', base], { encoding: 'utf8' }).trim()).toBe(base);
    expect(failIfNetworkWasTried).not.toThrow();
  });
});
