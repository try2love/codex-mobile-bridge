'use strict';
const {execFileSync} = require('node:child_process');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const root = path.resolve(__dirname, '..');
const metadata = JSON.parse(execFileSync('cargo', ['metadata', '--locked', '--format-version=1', '--no-deps'], {cwd: root}));
const allowed = {
  'bridge-domain': [],
  'bridge-cloud-protocol': [],
  'bridge-network': [],
  'bridge-relay': [],
  'bridge-dsh-package': [],
  'bridge-tools': ['bridge-dsh-package', 'bridge-platform'],
  'bridge-platform': [],
  'bridge-app': ['bridge-domain'],
  'bridge-cli': ['bridge-gateway', 'bridge-storage', 'bridge-transport'],
  'bridge-storage': ['bridge-domain', 'bridge-app'],
  'bridge-model-catalog': ['bridge-domain'],
  'bridge-codex': ['bridge-domain', 'bridge-app', 'bridge-platform', 'bridge-model-catalog'],
  'bridge-claude': ['bridge-domain', 'bridge-platform'],
  'bridge-zcode': [],
  'bridge-providers': ['bridge-claude', 'bridge-domain', 'bridge-dsh-package', 'bridge-platform'],
  'bridge-transport': ['bridge-domain', 'bridge-app', 'bridge-network'],
  'bridge-remote': ['bridge-domain', 'bridge-app', 'bridge-claude', 'bridge-codex', 'bridge-transport', 'bridge-model-catalog', 'bridge-platform', 'bridge-providers'],
  'bridge-gateway': ['bridge-domain', 'bridge-cloud-protocol', 'bridge-app', 'bridge-network', 'bridge-storage', 'bridge-codex', 'bridge-zcode', 'bridge-providers', 'bridge-platform'],
  'bridge-desktop': ['bridge-app', 'bridge-codex', 'bridge-domain', 'bridge-dsh-package', 'bridge-gateway', 'bridge-model-catalog', 'bridge-providers', 'bridge-storage', 'bridge-transport', 'bridge-platform', 'bridge-zcode'],
};
const external = {
  'bridge-domain': ['serde', 'uuid'],
  'bridge-cloud-protocol': ['anyhow', 'base64', 'sha2', 'snow', 'url', 'uuid', 'zeroize'],
  'bridge-dsh-package': ['anyhow', 'flate2', 'hex', 'same-file', 'serde_json', 'sha2', 'tar', 'tempfile', 'zip'],
  'bridge-network': ['serde', 'serde_json', 'url'],
  'bridge-relay': ['anyhow', 'axum', 'base64', 'flate2', 'futures-util', 'hex', 'rand', 'rusqlite', 'serde', 'serde_json', 'sha2', 'subtle', 'tokio', 'tokio-stream', 'tokio-util'],
  'bridge-model-catalog': ['reqwest', 'serde_json'],
  'bridge-app': ['anyhow', 'async-trait', 'uuid'],
  'bridge-storage': ['anyhow', 'aws-lc-rs', 'base64', 'hex', 'hmac', 'libc', 'pbkdf2', 'rand', 'rusqlite', 'serde', 'serde_json', 'sha2', 'subtle', 'tempfile', 'time', 'url', 'uuid', 'windows-sys', 'zeroize'],
  'bridge-claude': ['anyhow', 'base64', 'semver', 'serde', 'serde_json', 'sha2', 'time', 'tokio', 'uuid'],
  'bridge-zcode': ['base64', 'futures-util', 'reqwest', 'rusqlite', 'serde', 'serde_json', 'sha2', 'tokio', 'tokio-tungstenite', 'url', 'uuid', 'zeroize'],
  'bridge-providers': ['anyhow', 'base64', 'hex', 'hmac', 'libc', 'reqwest', 'rusqlite', 'serde', 'serde_json', 'sha2', 'tempfile', 'time', 'tokio', 'tokio-util', 'url', 'uuid', 'zeroize'],
  'bridge-desktop': ['anyhow', 'aws-lc-rs', 'base64', 'hex', 'open', 'qrcode', 'reqwest', 'serde', 'serde_json', 'sha2', 'tauri', 'tauri-build', 'tauri-plugin-dialog', 'tempfile', 'tokio', 'uuid', 'windows-sys', 'zeroize'],
  'bridge-tools': ['anyhow', 'base64', 'flate2', 'hex', 'quick-xml', 'regex', 'serde', 'serde_json', 'sha2', 'tempfile', 'tokio', 'toml', 'url', 'uuid'],
};
assert.deepEqual(metadata.packages.map(pkg => pkg.name).sort(), Object.keys(allowed).sort(), 'Unclassified workspace package');
const graph = new Map();
for (const pkg of metadata.packages) {
  const edges = new Set();
  for (const dep of pkg.dependencies) {
    const edge = `${pkg.name} -> ${dep.name}`;
    if (dep.path || dep.name in allowed) {
      if (pkg.name === 'bridge-gateway' && dep.name === 'bridge-dsh-package' && dep.kind === 'dev') continue;
      assert.ok(allowed[pkg.name].includes(dep.name), `Forbidden local dependency: ${edge}`);
      edges.add(dep.name);
    } else if (external[pkg.name] && dep.kind !== 'dev') {
      assert.ok(external[pkg.name].includes(dep.name), `Forbidden core dependency: ${edge}`);
    }
    if (dep.name === 'tauri' || dep.name.startsWith('tauri-')) assert.equal(pkg.name, 'bridge-desktop', edge);
    if (dep.name === 'axum') assert.ok(pkg.name === 'bridge-gateway' || pkg.name === 'bridge-relay', edge);
  }
  graph.set(pkg.name, edges);
}
function visit(name, chain) {
  assert.ok(!chain.includes(name), `Cycle: ${[...chain, name].join(' -> ')}`);
  for (const dep of graph.get(name)) visit(dep, [...chain, name]);
}
for (const name of graph.keys()) visit(name, []);
assert.ok(graph.get('bridge-cli').has('bridge-gateway'), 'bridge-cli must link the gateway library');
for (const [name, edges] of graph) {
  if (name !== 'bridge-tools') assert.ok(!edges.has('bridge-tools'), `${name} must not depend on bridge-tools`);
}
const desktopPackage = metadata.packages.find(pkg => pkg.name === 'bridge-desktop');
assert.ok(desktopPackage.features['installed-windows-package'], 'The desktop must define an explicit Windows installed-package feature');
const desktopEntrypoint = fs.readFileSync(path.join(root, 'rust', 'desktop', 'src', 'desktop.rs'), 'utf8');
assert.match(desktopEntrypoint, /tauri::async_runtime::set\(runtime\.handle\(\)\.clone\(\)\)/, 'The desktop must own its asynchronous runtime instead of leaving child cleanup to a process-exit destructor');
assert.match(desktopEntrypoint, /tauri::RunEvent::ExitRequested \{ code, api, \.\. \}/, 'The desktop must coordinate shutdown before accepting a Tauri exit request');
// Session commands also drop handles named runtime. Only the ExitRequested arm owns Tokio.
const exitHandler = desktopEntrypoint.match(/tauri::RunEvent::ExitRequested \{ code, api, \.\. \} => \{[\s\S]*?^        \}/m)?.[0];
assert.ok(exitHandler, 'The desktop exit handler must be present');
const prevented = exitHandler.indexOf('api.prevent_exit()');
const cleaned = exitHandler.indexOf('runtime.block_on(shutdown.shutdown())');
const dropped = exitHandler.indexOf('drop(runtime)');
const exited = exitHandler.indexOf('exit_app.exit(exit_code)');
assert.ok(prevented >= 0 && prevented < cleaned, 'Tauri process exit must remain pending while the Bridge-owned children shut down');
assert.ok(cleaned < dropped, 'The managed Tauri runtime must wait for owned-subprocess cleanup before it is dropped');
assert.ok(dropped < exited, 'Tauri can accept exit only after its background runtime is fully stopped');
const cliTree = execFileSync('cargo', ['tree', '--locked', '-p', 'bridge-cli', '--edges', 'normal,build', '--prefix', 'none'], {cwd: root, encoding: 'utf8'});
assert.doesNotMatch(cliTree, /^(?:bridge-desktop|tauri(?:-\S+)?|wry|gtk|webkit2gtk|tray-icon|gio) /m, 'The CLI must build without a desktop runtime');
const relayTree = execFileSync('cargo', ['tree', '--locked', '-p', 'bridge-relay', '--edges', 'normal,build', '--prefix', 'none'], {cwd: root, encoding: 'utf8'});
assert.doesNotMatch(relayTree, /^(?:bridge-desktop|bridge-gateway|tauri(?:-\S+)?|wry|gtk|webkit2gtk|tray-icon|gio) /m, 'The shared relay service must remain headless and independent of desktop or local gateway crates');
const desktopTree = execFileSync('cargo', ['tree', '--locked', '-p', 'bridge-desktop', '--edges', 'normal,build', '--prefix', 'none'], {cwd: root, encoding: 'utf8'});
assert.ok(graph.get('bridge-desktop').has('bridge-gateway'), 'The desktop must own the embedded Gateway');
assert.doesNotMatch(desktopTree, /^(?:bridge-relay|bridge-remote) /m, 'The desktop must keep the Relay and remote helper executables independent');
assert.ok(graph.get('bridge-desktop').has('bridge-transport'), 'The desktop may use typed SSH helper transport without linking a Gateway');
const rustTree = execFileSync('cargo', ['tree', '--locked', '--workspace', '--edges', 'normal,build', '--prefix', 'none'], {cwd: root, encoding: 'utf8'});
assert.doesNotMatch(
  rustTree,
  /^(?:pyo3(?:-|$)|pyo3-ffi(?:-|$)|pyo3-macros(?:-|$)|python(?:-|$)|node-sys(?:-|$)|electron(?:-|$)|neon(?:-|$)) /m,
  'Rust clients must not acquire Python, Node native, or Electron runtime crates',
);

function sourceFiles(directory, extensions) {
  const files = [];
  for (const entry of fs.readdirSync(directory, {withFileTypes: true})) {
    const file = path.join(directory, entry.name);
    if (entry.isDirectory()) files.push(...sourceFiles(file, extensions));
    else if (extensions.test(entry.name)) files.push(file);
  }
  return files;
}

function rustSourceFiles(directory) {
  return sourceFiles(directory, /\.(?:rs|toml|json|js)$/);
}

const retiredPythonMarkers = [
  /\bdesktop\.py\b/i,
  /\bCMB_PYTHON\b/,
  /\bPyInstaller\b/i,
  /Command::new\(\s*["']python(?:3)?["']\s*\)/,
  /(?:spawn|exec)(?:File|Sync)?\(\s*["']python(?:3)?["']/i,
];
for (const file of rustSourceFiles(path.join(root, 'rust')).filter(file => !file.startsWith(path.join(root, 'rust', 'tools') + path.sep))) {
  const source = fs.readFileSync(file, 'utf8');
  for (const marker of retiredPythonMarkers) {
    assert.doesNotMatch(source, marker, `Rust/Tauri source must not invoke the retired Python runtime: ${path.relative(root, file)}`);
  }
  assert.doesNotMatch(source, /\bgetAuthStatus\b/, `Rust clients must not reintroduce the retired Codex credential-export method: ${path.relative(root, file)}`);
}

const retiredDesktopFrontendMarkers = [
  /\bdesktop\.py\b/i,
  /\bCMB_PYTHON\b/i,
  /\bPyInstaller\b/i,
  /\belectron\b/i,
  /\b(?:local-service(?:-host)?|localServiceHost|serveWindowsLocal|createManagementWorker|workerFor)\b/i,
  /\bbridge-gatewayd\b/i,
  /\b(?:cli-network|direct[-_ ]?codex|codex[-_ ]?direct|legacy[-_ ]?direct)\b/i,
];
const frontendResourceExtensions = /\.(?:html|js|json|css)$/;
function desktopFrontendFiles() {
  const manifest = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'));
  const files = [path.join(root, 'rust', 'desktop', 'adapter.js')];
  for (const configured of manifest.build?.files || []) {
    const relative = configured.replace(/\/\*+$/, '');
    if (relative === 'desktop') {
      files.push(...sourceFiles(path.join(root, 'desktop'), frontendResourceExtensions));
      continue;
    }
    if (!relative.startsWith('web/')) continue;
    const candidate = path.join(root, relative);
    if (!fs.existsSync(candidate)) continue;
    if (fs.statSync(candidate).isDirectory()) files.push(...sourceFiles(candidate, frontendResourceExtensions));
    else if (frontendResourceExtensions.test(candidate)) files.push(candidate);
  }
  return [...new Set(files)];
}
for (const file of desktopFrontendFiles()) {
  const source = fs.readFileSync(file, 'utf8');
  for (const marker of retiredDesktopFrontendMarkers) {
    assert.doesNotMatch(
      source,
      marker,
      `Tauri frontend must not reference retired Electron/Python/local-service/Direct Codex paths: ${path.relative(root, file)}`,
    );
  }
}

const desktopGatewayMarkers = [
  /\baxum::/,
  /\btokio::net::(?:TcpListener|TcpSocket)\b/,
];
for (const file of rustSourceFiles(path.join(root, 'rust', 'desktop'))) {
  const source = fs.readFileSync(file, 'utf8').replace(/\n#\[cfg\(test\)\]\s*mod tests\s*\{[\s\S]*$/g, '\n');
  for (const marker of desktopGatewayMarkers) {
    assert.doesNotMatch(
      source,
      marker,
      `Tauri desktop must not host a Bridge Gateway or HTTP listener: ${path.relative(root, file)}`,
    );
  }
}

const platformSourceFiles = rustSourceFiles(path.join(root, 'rust', 'platform')).filter(file => file.endsWith('.rs'));
const nativeCodexSocketFile = path.join(root, 'rust', 'platform', 'src', 'codex_runtime.rs');
// The original App's one-writer provider is separate from desktop/CLI
// management IPC. Only these exact OS adapters may mention this transport.
const hostedPipeFile = path.join(root, 'rust', 'platform', 'src', 'codex_hosted_pipe.rs');
const codexPrivateFile = path.join(root, 'rust', 'platform', 'src', 'codex_private.rs');
const hostedPipeSource = fs.readFileSync(hostedPipeFile, 'utf8');
const codexPrivateSource = fs.readFileSync(codexPrivateFile, 'utf8');
assert.match(hostedPipeSource, /cmb-codex-hosted-/, 'The Hosted provider must use its fixed private namespace');
assert.match(hostedPipeSource, /validate_name\(name\)\?/, 'Every Hosted provider endpoint must validate its fixed namespace');
for (const proof of ['GetNamedPipeClientProcessId', 'GetNamedPipeServerProcessId', 'GetNamedPipeClientSessionId', 'GetNamedPipeServerSessionId', 'process_snapshot_for_pid', 'verify_peer', 'HostedProcessChain']) {
  assert.ok(hostedPipeSource.includes(proof), `Hosted native provider identity proof is missing: ${proof}`);
}
assert.match(codexPrivateSource, /reject_remote_clients\(true\)/, 'Hosted provider transport must reject remote clients');
assert.match(codexPrivateSource, /pub\(crate\) fn create_pipe/, 'The generic SID-private creator must remain crate-private');
assert.match(codexPrivateSource, /SE_DACL_PROTECTED/, 'Hosted provider transport must verify protected user-only ACLs');
assert.match(fs.readFileSync(path.join(root, 'rust/codex/src/hosted/client.rs'), 'utf8'), /pub\(crate\) async fn connect_admitted/, 'Other crates must enter through an OS-verified Hosted endpoint');
assert.match(fs.readFileSync(path.join(root, 'rust/codex/src/app_server/client.rs'), 'utf8'), /pub\(crate\) fn from_hosted/, 'Other crates must not construct a Hosted transport without admission');
const platformServiceMarkers = [
  /\bbridge_gateway\b/,
  /\bRunningGateway\b/,
  /\baxum::/,
  /\b(?:TcpListener|TcpSocket)\b/,
  /\b(?:UnixListener|UnixDatagram)\b/,
  /(?:std|tokio)::(?:os::unix::net|net)::\{[^}]*\bUnix(?:Listener|Datagram)\b/,
  /bridge-gatewayd/i,
  /named[ _-]?pipe/i,
  /(?:std|tokio)::os::windows::named_pipe/,
  /\b(?:CreateNamedPipe(?:A|W)?|ConnectNamedPipe|WaitNamedPipe(?:A|W)?)\b/i,
];
for (const file of platformSourceFiles) {
  let source = fs.readFileSync(file, 'utf8');
  if (path.resolve(file) === path.resolve(nativeCodexSocketFile)) {
    source = source.replace(
      /\n#\[cfg\(all\(test,\s*target_os\s*=\s*"linux"\)\)\]\s*mod\s+linux_codex_owner_tests\s*\{[\s\S]*$/,
      '\n',
    );
    assert.match(source, /app-server-control\.sock/, 'The socket exception must identify Codex native app-server traffic');
    assert.match(source, /UnixStream::connect/, 'The Linux Codex socket exception must remain client-only');
    assert.match(source, /AF_UNIX/, 'The Windows Codex socket exception must remain client-only');
  }
  for (const marker of platformServiceMarkers) {
    if ([hostedPipeFile, codexPrivateFile].some(allowedFile => path.resolve(file) === path.resolve(allowedFile))
        && (marker.source === 'named[ _-]?pipe' || marker.source === '(?:std|tokio)::os::windows::named_pipe')) continue;
    assert.doesNotMatch(
      source,
      marker,
      `The platform adapter must not host Bridge services or management IPC: ${path.relative(root, file)}`,
    );
  }
  if (/\b(?:UnixStream|AF_UNIX|SOCK_STREAM)\b/.test(source)) {
    assert.equal(
      path.resolve(file),
      path.resolve(nativeCodexSocketFile),
      `Only the Codex native app-server adapter may connect through AF_UNIX: ${path.relative(root, file)}`,
    );
  }
}

const desktopHostFiles = [
  ...rustSourceFiles(path.join(root, 'rust', 'desktop')),
  ...rustSourceFiles(path.join(root, 'rust', 'cli')),
].filter(file => file.endsWith('.rs'));
const retiredBridgeManagementIpc = [
  /bridge-gatewayd/i,
  /named[ _-]?pipe/i,
  /\b(?:UnixListener|UnixStream|UnixDatagram)\b/,
  /(?:std|tokio)::(?:os::unix::net|net)::\{[^}]*\bUnix(?:Listener|Stream|Datagram)\b/,
  /(?:std|tokio)::os::windows::named_pipe/,
  /\b(?:CreateNamedPipe(?:A|W)?|ConnectNamedPipe|WaitNamedPipe(?:A|W)?)\b/i,
];
const cliBrowserSmoke = fs.readFileSync(path.join(root, 'scripts', 'smoke-rust-web.cjs'), 'utf8');
assert.doesNotMatch(
  cliBrowserSmoke,
  /cmb-cli-v1|controlSocket|net\.createConnection\(\{\s*path:/,
  'The Linux CLI browser smoke must not depend on a Bridge management socket',
);
for (const file of desktopHostFiles) {
  const source = fs.readFileSync(file, 'utf8');
  for (const marker of retiredBridgeManagementIpc) {
    assert.doesNotMatch(
      source,
      marker,
      `Desktop/CLI hosts must not recreate Bridge management IPC: ${path.relative(root, file)}`,
    );
  }
}

const windowsPackager = fs.readFileSync(path.join(root, 'scripts', 'package-rust-windows.ps1'), 'utf8');
assert.match(
  windowsPackager,
  /cargo\s+build[^\r\n]*--features\s+installed-windows-package/,
  'The complete Windows package must opt into installed-package-only behavior',
);
assert.match(
  windowsPackager,
  /resources[\\/]remote[\\/]bridge-remote-linux-x64/i,
  'The Windows Tauri package must bundle the verified Linux x64 SSH helper resource',
);
assert.doesNotMatch(windowsPackager, /bridge-gatewayd/i, 'The Windows Tauri package must not bundle a Gateway worker');
console.log(`Rust boundaries verified: ${graph.size} packages; runtime crates do not depend on bridge-tools`);
