// Keep the App's native stdin/stdout and lifetime under its signed Node runtime.
// No protocol messages, config files or environment defaults are written here.
'use strict';
const {spawn} = require('node:child_process');
const fs = require('node:fs');

const [descriptor, executable, ...arguments_] = process.argv.slice(2);
const control = Number(descriptor);
if (!Number.isInteger(control) || control < 3 || !executable) process.exit(64);
const env = {...process.env, CODEX_CLI_PATH: executable};
delete env.CMB_CODEX_DESKTOP_CONFIGURATION;
const child = spawn(executable, arguments_, {env, stdio: 'inherit'});
child.once('spawn', () => {
  fs.writeSync(control, JSON.stringify({pid: child.pid}) + '\n');
  fs.closeSync(control);
});
child.once('error', error => {
  console.error('Codex native supervisor: ' + error.message);
  process.exitCode = 1;
});
// App EOF reaches the native child's original stdin directly. A lifecycle
// signal is forwarded only to this child; a Bridge follower never owns it.
for (const signal of ['SIGTERM', 'SIGINT']) process.on(signal, () => child.kill(signal));
child.once('exit', (code, signal) => {
  process.exitCode = code ?? (signal === 'SIGINT' ? 130 : 143);
});
