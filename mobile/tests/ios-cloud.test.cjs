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
  assert.match(pairing, /"binding": binding, "code": code/);
});

test('iOS home cloud entry shares the scan button theme and keeps a single label and connection order', () => {
  const connections = method('private func homeConnections()', 'private func computerManagement(');
  assert.match(connections, /button\(MobileStrings\.text\("云服务"\), symbol: "icloud", primary: true\)/);
  assert.match(connections, /button\(MobileStrings\.text\("扫码连接电脑"\), symbol: "qrcode\.viewfinder", primary: true\)/);
  assert.doesNotMatch(connections, /subtitle|systemTeal|background\.backgroundColor\s*=|contentHorizontalAlignment|UIGraphicsImageRenderer|cloud\.configuration\?\.contentInsets/);
  assert.match(connections, /let connections = card\(\[cloud, scan, secondary\]\)[\s\S]*cloud\.heightAnchor\.constraint\(equalTo: scan\.heightAnchor\)\.isActive = true[\s\S]*return connections/);
  assert.match(connections, /arrangedSubviews: \[address, dsh\]/);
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

test('iOS uses the native language for direct and cloud workspaces without replacing the active WebView', () => {
  const settings = method('private func populateSettings(', 'private func refreshCachedUpdate(');
  assert.match(settings, /UISegmentedControl\(items: \["简体中文", "English"\]\)/);
  assert.match(settings, /defaults\.set\(language, forKey: "bridge-language"\)/);
  assert.match(settings, /GatewayURL\.same\(url, self\.documentAddress\)[\s\S]*?BridgeNativeLanguage\?\.apply/);
  const prompt = method('if prompt == "codexbridge-language:"', 'guard prompt == "codexbridge-copy:"');
  assert.match(prompt, /webView === web, frame\.isMainFrame,[\s\S]+GatewayURL\.same\(source, documentAddress\)[\s\S]+GatewayURL\.same\(current, documentAddress\)/);
  assert.ok(prompt.indexOf('completionHandler(MobileStrings.language)') > prompt.indexOf('GatewayURL.same(current, documentAddress)'));
  assert.match(prompt, /guard \["zh", "en"\]\.contains\(language\)/);
  assert.match(method('private func appIconsMenu()', 'private func uuContext()'), /collapsed \? "eye" : "eye\.slash"/);
});

test('iOS lets people return to the notification computer picker and rejects stale contents', () => {
  const inbox = method('@objc private func inbox()', '@objc private func active()');
  assert.doesNotMatch(inbox, /knownConnection\(origin\)/);
  assert.match(inbox, /notificationOrigins \+ paired/);
  assert.match(inbox, /sheet\.pushViewController\(page/);
  assert.match(inbox, /status\.superview === content/);
  assert.match(inbox, /self\.bindingRevision == revision/);
  assert.match(inbox, /self\.notificationCloud\(address\)\?\.binding == cloudBinding/);
});
