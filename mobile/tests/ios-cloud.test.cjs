'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const root = path.resolve(__dirname, '../..');
const read = name => fs.readFileSync(path.join(root, name), 'utf8');
const app = read('mobile/ios/BridgePreview/App.swift');
function method(start, end) { return app.slice(app.indexOf(start), app.indexOf(end, app.indexOf(start))); }

test('iOS cloud is a main-target native feature with its library and upstream license', () => {
  const project = read('mobile/ios/BridgePreview.xcodeproj/project.pbxproj');
  const account = read('mobile/ios/BridgePreview/CloudAccount.swift');
  assert.match(project, /CloudAccount\.swift in Sources/);
  assert.match(project, /LICENSE\.upstream in Resources/);
  assert.match(project, /CMB_CLOUD_LIBRARY_PATH = "\$\(DERIVED_FILE_DIR\)\/cloud-native\/\$\(CMB_CLOUD_RUST_TARGET\)\/libcmb_cloud\.a"/);
  assert.match(project, /OTHER_LDFLAGS = \([^\n]+"\$\(CMB_CLOUD_LIBRARY_PATH\)"/);
  assert.match(project, /build-mobile-cloud-prototype\.py/);
  assert.match(project, /aarch64-apple-ios-sim/);
  assert.match(account, /@_silgen_name\("cmb_cloud_call"\)/);
  assert.doesNotMatch(account + app, /CMB_CLOUD_PROTOTYPE/);
  const builder = read('scripts/build-mobile-ios.py');
  for (const source of ['mobile/shared/cloud', 'scripts/build-mobile-cloud-prototype.py', 'mobile/ios/BridgePreview/CloudAccount.swift']) assert.ok(builder.includes(source), source);
  assert.match(builder, /'LICENSE', 'NOTICE', 'LICENSE\.upstream'/);
});

test('iOS settings opens the independent cloud page and pairing is an explicit device action', () => {
  const settings = method('@objc private func settings()', 'private func checkUpdate(');
  assert.match(settings, /MobileStrings\.text\("云服务"\)[^\n]+/);
  assert.match(settings, /self\?\.cloudDirectory\(\)/);
  const directory = method('private func cloudDirectory()', 'private func addCloud(');
  assert.match(directory, /MobileStrings\.text\("国内直连最佳"\)/);
  assert.match(app, /"国内直连最佳": "Best for direct access in China"/);
  const refresh = method('private func refreshCloud()', 'private func renderCloud(');
  assert.doesNotMatch(refresh, /requestPairing|"op": "pair"/);
  const pairing = method('private func pairCloud(', 'private func openCloud(');
  assert.match(pairing, /"op": "requestPairing"/);
  assert.match(pairing, /"op": "pair"/);
  assert.match(pairing, /scan\(result: pair\)/);
  assert.match(pairing, /let trimmed = code\.trimmingCharacters[\s\S]*guard !trimmed\.isEmpty/);
  assert.match(pairing, /"binding": binding, "code": trimmed/);
  assert.match(pairing, /draft: trimmed, error: reason/);
  assert.equal(pairing.match(/"op": "pair"/g).length, 1);
});

test('iOS home presents cloud and direct choices with all direct routes', () => {
  const connections = method('private func homeConnections()', 'private func computerManagement(');
  assert.match(connections, /option\("云端", "icloud"[\s\S]*option\("直连", "link"[\s\S]*connections.distribution = .fillEqually/);
  assert.match(connections, /self\.addCloud\(\).*self\.cloudDirectory\(\)/);
  assert.match(connections, /direct\.showsMenuAsPrimaryAction = true/);
  for (const route of ['scan', 'manualAddress', 'manualDsh']) assert.ok(connections.includes(`self?.${route}()`));
  assert.match(app, /preferredContentSizeCategory.isAccessibilityCategory \? .vertical : .horizontal/);
});

test('notification routing reuses only the active verified gateway root, including prefixed origins', () => {
  const connect = method('private func connect(', 'let pendingRecent =');
  for (const check of ['origin == address', 'saved.contains(address)', 'pageReady', 'connectionError == nil',
    'GatewayURL.same(current, documentAddress)', 'GatewayURL.apiPath(current, documentAddress) == "/"',
    'GatewayURL.same(url, address)', 'GatewayURL.apiPath(url, address) == "/"', 'url.query == nil',
    'fragment.contains("~")', '!removingOfflineRoutes.contains(address)', 'selectPrimary(.chats)']) {
    assert.ok(connect.includes(check), check);
  }
  assert.match(connect, /callAsyncJavaScript\("location.hash = fragment", arguments: \["fragment": fragment\]/);
});

test('a verified cloud loopback view keeps direct gateway settings and uses a private WebView', () => {
  const connect = method('private func connect(', '@objc private func refresh()');
  assert.match(connect, /if cloud == nil \{ var all = saved;[^\n]+defaults\.set\(address, forKey: "active"\)/);
  assert.match(connect, /cloudView \? \.nonPersistent\(\) : \.default\(\)/);
  const open = method('private func openCloud(', 'private var web: WKWebView?');
  assert.match(open, /CloudConnection\(value: value/);
  assert.match(open, /self\.connect\(target, address: connection\.archiveOrigin, cloud: connection\)/);
  assert.doesNotMatch(open, /UIApplication\.shared\.open|SFSafariViewController/);
});
