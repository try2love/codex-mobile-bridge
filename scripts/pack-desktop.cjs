'use strict';
const {execFileSync} = require('node:child_process');
const path = require('node:path');

const options = {cwd: path.resolve(__dirname, '..'), stdio: 'inherit', windowsHide: true};
if (process.argv.length !== 2) throw new Error('pack:desktop builds a native, unpacked desktop for this host.');

switch (process.platform) {
  case 'win32': {
    const shell = path.join(process.env.SystemRoot, 'System32/WindowsPowerShell/v1.0/powershell.exe');
    execFileSync(shell, ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', 'scripts/package-rust-windows.ps1', '-Unpacked'], options);
    break;
  }
  case 'linux':
    execFileSync('bash', ['scripts/cargo-linux.sh', 'package-linux', 'desktop', '--unpacked'], options);
    break;
  case 'darwin':
    execFileSync('bash', ['scripts/package-rust-macos.sh', '--unpacked'], options);
    break;
  default:
    throw new Error('Unsupported desktop platform: ' + process.platform);
}
