#!/usr/bin/env node
/**
 * Run a command with no way out of this machine: in a network of its own that has the
 * loopback interface and nothing else (lib/harness.cjs). For trying things by hand:
 *
 *   mise exec node@22 -- node tools/e2e/jail.cjs bash
 *
 * gives a shell in which the stand-in (stub-source.cjs), a service and replay.cjs can be
 * started and reach each other, and nothing else. When the command ends, every attempt to
 * reach an outside host that was made around the stand-in (a name looked up, a connection
 * to port 80 or 443) is listed, and the exit status is 3 if there was one.
 */
const { spawn } = require('child_process');
const { enterJail, startTraps } = require('./lib/harness.cjs');

async function main() {
  const command = process.argv.slice(2);
  if (command.length === 0) { console.error('usage: jail.cjs <command> [arguments]'); process.exit(2); }
  if (!enterJail({})) { console.error('jail.cjs: no jail on this machine'); process.exit(2); }
  const traps = await startTraps();
  const child = spawn(command[0], command.slice(1), { stdio: 'inherit' });
  child.on('error', (err) => { console.error(String(err.message)); process.exit(127); });
  for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, () => child.kill(signal));
  child.on('exit', (code) => {
    const attempts = traps.attempts.slice();
    traps.close();
    if (attempts.length) { console.error(`attempts to leave the machine around the stand-in:\n${JSON.stringify(attempts, null, 1)}`); process.exit(3); }
    process.exit(code ?? 1);
  });
}

main().catch((err) => { console.error(err.stack || String(err)); process.exit(1); });
