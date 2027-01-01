'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const root = path.resolve(__dirname, '../..');
const read = value => fs.readFileSync(path.join(root, value), 'utf8');
const shared = ['channel-link.js', 'mobile-ui.js', 'mobile-clipboard.js', 'mobile-system-bars.js', 'mobile-offline.js'];
const android = [...shared, 'mobile-session.js'];

test('both Android variants register the downloaded-file viewer provider', () => {
  for (const manifest of ['mobile/android/AndroidManifest.xml', 'mobile/android-push/AndroidManifest.xml']) {
    const source = read(manifest);
    assert.match(source, /<provider[^>]*android:name="io\.github\.try2love\.codexbridge\.DownloadProvider"[^>]*android:exported="false"[^>]*android:grantUriPermissions="true"/);
  }
});

test('both Android hosts declare the same private background monitoring service', () => {
  for (const manifest of ['mobile/android/AndroidManifest.xml', 'mobile/android-push/AndroidManifest.xml']) {
    const source = read(manifest);
    for (const permission of ['FOREGROUND_SERVICE', 'FOREGROUND_SERVICE_SPECIAL_USE', 'ACCESS_NETWORK_STATE']) {
      assert.ok(source.includes(`android.permission.${permission}`), `${manifest}: ${permission}`);
    }
    const service = source.match(/<service[^>]*android:name="io\.github\.try2love\.codexbridge\.MonitorService"[\s\S]*?<\/service>/)?.[0];
    assert.ok(service, manifest);
    assert.match(service, /android:exported="false"/);
    assert.match(service, /android:foregroundServiceType="specialUse"/);
    assert.match(service, /android\.app\.PROPERTY_SPECIAL_USE_FGS_SUBTYPE/);
  }
});

function xcodeObjects() {
  const source = read('mobile/ios/BridgePreview.xcodeproj/project.pbxproj');
  return new Map([...source.matchAll(/([A-F0-9]{24})(?: \/\*[^*]*\*\/)? = \{([\s\S]*?)\};/g)]
    .map(([, id, body]) => [id, body.replace(/\/\*[\s\S]*?\*\//g, '')]));
}
const field = (body, name) => body.match(new RegExp(`\\b${name} = ([^;]+);`))?.[1].trim().replace(/^"|"$/g, '');
const ids = value => value.match(/[A-F0-9]{24}/g) || [];

test('iOS target packages each shared script exactly once and compiles its resource loader', () => {
  const objects = xcodeObjects();
  const target = [...objects.values()].find(body => field(body, 'isa') === 'PBXNativeTarget' && field(body, 'name') === 'BridgePreview');
  assert.ok(target);
  const phases = ids(field(target, 'buildPhases')).map(id => objects.get(id));
  function files(kind) {
    const phase = phases.find(body => field(body, 'isa') === kind);
    assert.ok(phase, kind);
    return ids(field(phase, 'files')).map(id => objects.get(field(objects.get(id), 'fileRef')));
  }
  const resources = files('PBXResourcesBuildPhase');
  const scripts = resources.filter(body => field(body, 'path').startsWith('../shared/web/') && field(body, 'path').endsWith('.js'));
  assert.equal(scripts.length, shared.length);
  for (const name of shared) {
    const matches = scripts.filter(body => field(body, 'path') === '../shared/web/' + name);
    assert.equal(matches.length, 1, name);
    assert.equal(field(matches[0], 'sourceTree'), 'SOURCE_ROOT');
    assert.equal(fs.readFileSync(path.resolve(root, 'mobile/ios', field(matches[0], 'path')), 'utf8'), read('mobile/shared/web/' + name));
  }
  assert.equal(files('PBXSourcesBuildPhase').filter(body => field(body, 'path') === 'WebScripts.swift').length, 1);
  const ordinary = read('rust/tools/src/bin/build-mobile-android.rs'), push = read('mobile/android-push/build.gradle');
  const shellPhase = phases.find(body => field(body, 'isa') === 'PBXShellScriptBuildPhase' && body.includes('build-offline-shell'));
  for (const build of [shellPhase, ordinary, push]) assert.match(build, /build-offline-shell/);
});

test('packaged offline routes load the gateway shell and its public chat components', t => {
  const scratch = process.env.BRIDGE_MOBILE_TEST_WORK || path.join(root, '.tmp');
  fs.mkdirSync(scratch, {recursive:true});
  const output = fs.mkdtempSync(path.join(scratch, 'offline-shell-test-'));
  t.after(() => fs.rmSync(output, {recursive:true, force:true}));
  require('node:child_process').execFileSync('cargo',
    ['run', '--locked', '--quiet', '-p', 'bridge-tools', '--bin', 'build-offline-shell', '--', output], {cwd:root});
  const manifest = JSON.parse(fs.readFileSync(path.join(output, 'manifest.json')));
  const asset = url => fs.readFileSync(path.join(output, manifest[url]), 'utf8');
  assert.equal(manifest['/offline-reader.html'], manifest['/']);
  assert.equal(manifest['/index.html'], manifest['/']);
  assert.match(asset('/'), /<html data-bridge-offline /);
  for (const id of ['app','sidebar','sessions','chat','timeline','messages']) assert.ok(asset('/').includes('id="'+id+'"'),id);
  const controls = fs.readFileSync(path.join(output, 'native-list.js'), 'utf8');
  assert.ok(controls.includes(read('web/features/clients/project-order.js')));
  assert.ok(controls.includes('.project-move'));
  assert.ok(!Object.values(manifest).includes('native-list.js'));
  assert.match(asset('/timeline.js'), /class ChatTimeline/);
  assert.match(asset('/app.js'), /class |function renderList/);
  for (const name of ['client-navigation.css','desktop-sessions.css','style.css','vendor/markdown-it.min.js']) {
    assert.ok(asset('/'+name).length > 1000,name);
  }
});

test('ordinary APK and push Gradle package the same scripts without overlapping filenames', () => {
  const gradle = read('mobile/android-push/build.gradle');
  const gradleDirs = [...gradle.match(/assets\.srcDirs = \[([^\]]+)\]/)[1].matchAll(/'([^']+)'/g)]
    .map(([, value]) => path.resolve(root, 'mobile/android-push', value));
  const builder = read('rust/tools/src/bin/build-mobile-android.rs');
  // Read only the asset inputs; never import a build script with compiler side effects.
  const sources = builder.match(/const ASSET_JS_DIRS: &\[&str\] = &\[([\s\S]*?)\];/);
  assert.ok(sources);
  assert.match(builder, /fs::copy\(&path, assets_out\.join\(path\.file_name\(\)\.unwrap\(\)\)\)/);
  const buildDirs = [...sources[1].matchAll(/"([^"]+)"/g)]
    .map(([, value]) => path.resolve(root, value));
  assert.deepEqual(buildDirs, gradleDirs);
  for (const directories of [buildDirs, gradleDirs]) {
    const names = directories.flatMap(directory => fs.readdirSync(directory).filter(name => name.endsWith('.js')));
    assert.deepEqual(names.slice().sort(), android.slice().sort());
    assert.equal(new Set(names).size, names.length);
  }
  const loader = read('mobile/android/src/io/github/try2love/codexbridge/MobileWebScripts.java');
  assert.deepEqual([...loader.match(/for\(String asset:new String\[\]\{([^}]+)\}/)[1].matchAll(/"([^"]+\.js)"/g)].map(([, name]) => name),
    [android[0], 'offline-shell/native-list.js', ...android.slice(1)]);
  assert.match(loader, /throw new IllegalStateException\("Missing mobile layout",e\)/);
});

test('iOS missing resources stop connection visibly before replacing the current page', () => {
  const app = read('mobile/ios/BridgePreview/App.swift');
  const loader = read('mobile/ios/BridgePreview/WebScripts.swift');
  assert.match(loader, /init\(bundle: Bundle = \.main\) throws/);
  assert.match(loader, /guard let url = bundle\.url\(forResource: name, withExtension: "js"\) else \{\s+throw NSError/);
  assert.match(loader, /return try String\(contentsOf: url, encoding: \.utf8\)/);
  assert.doesNotMatch(loader, /try\?|fatalError|preconditionFailure/);
  const connect = app.slice(app.indexOf('private func connect('), app.indexOf('@objc private func refresh()'));
  assert.match(connect, /do \{ scripts = try WebScripts\(\) \}\s+catch \{ info\(error\.localizedDescription\); return \}/);
  assert.ok(connect.indexOf('try WebScripts()') < connect.indexOf('clear()'));
  for (const script of ['WebScripts.fixedViewport', 'appearanceScript', 'clipboardScript', 'systemBarsScript', 'offlineScript']) {
    assert.match(connect, new RegExp(`addUserScript\\(WKUserScript\\(source: ${script.replace('.', '\\.')}\\, injectionTime: \\.atDocumentEnd, forMainFrameOnly: true\\)\\)`));
  }
  assert.match(connect, /addUserScript\(WKUserScript\(source: "window\.BridgeMobileCapabilities = Object\.freeze\(\{ diagnosticsExport: true, fileDownload: true \}\);", injectionTime: \.atDocumentEnd, forMainFrameOnly: true\)\)/);
  assert.match(connect, /\(scripts\.route\+"\\n"\+scripts\.appearance\)\.replacingOccurrences\(of: "__BRIDGE_CLIPBOARD_TOKEN__", with: clipboardToken\)/);
  assert.match(connect, /scripts\.clipboard\.replacingOccurrences\(of: "__BRIDGE_CLIPBOARD_TOKEN__", with: clipboardToken\)/);
  assert.doesNotMatch(app, /private static let web(Appearance|Clipboard) =/);
});


test('native apps package client icons from the shared web source',()=>{
 const objects=xcodeObjects(),resources=[...objects.values()].find(body=>field(body,'isa')==='PBXResourcesBuildPhase'&&field(body,'files')?.includes('A00000000000000000000054'));
 const paths=ids(field(resources,'files')).map(id=>field(objects.get(field(objects.get(id),'fileRef')),'path'));
 const build=read('rust/tools/src/bin/build-mobile-android.rs'),gradle=read('mobile/android-push/build.gradle');
 for(const provider of ['codex','claude','deepseek','zcode','antigravity']){
   assert.ok(paths.includes('../../web/client-icons/'+provider+'.png'));
   assert.ok(build.includes('"'+provider+'"'));
 }
 assert.match(build,/root\.join\("web\/client-icons"\)\.join\(&icon\)/);
 assert.ok(gradle.includes('../../web/client-icons'));
});
