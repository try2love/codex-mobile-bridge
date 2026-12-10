'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),vm=require('node:vm'),fs=require('node:fs');const {stripTypeScriptTypes}=require('node:module');
function fixture(){let result={updateAvailable:1,versionName:'2.2.4',versionCode:121},check=null,opened=0,foreground=true;const changed=[],saved=new Map();
 const c=vm.createContext({preferences:{getPreferences:async()=>({getSync:(k,d)=>saved.get(k)??d,putSync:(k,v)=>saved.set(k,v),flush:async()=>{}})},bundleManager:{BundleFlag:{GET_BUNDLE_INFO_DEFAULT:0},getBundleInfoForSelfSync:()=>({name:'io.github.try2love.codexbridge.harmony.reviewtest',versionName:'2.2.3',versionCode:120})},
  updateManager:{UpdateAvailableCode:{LATER_VERSION_EXIST:1},ShowUpdateResultCode:{SHOW_DIALOG_SUCCESS:0},checkAppUpdate:async context=>{assert.equal(context.bundle,'test');return check?await check:result;},showUpdateDialog:async context=>{assert.equal(context.bundle,'test');opened++;return 0;}}});
 const s=fs.readFileSync('mobile/harmony/entry/src/main/ets/services/MobileUpdate.ets','utf8').replace(/^import .*;\r?\n/gm,'').replace(/export class/g,'class');vm.runInContext(stripTypeScriptTypes(s)+';globalThis.MobileUpdate=MobileUpdate;globalThis.MobileUpdateNotice=MobileUpdateNotice',c);
 return {Notice:c.MobileUpdateNotice,saved,Update:c.MobileUpdate,u:new c.MobileUpdate(s=>changed.push({...s})),ctx:{bundle:'test'},current:()=>foreground,set:v=>result=v,pending:p=>check=p,background:()=>foreground=false,opened:()=>opened,changed};}
test('Harmony version policy matches Android stable/prerelease ordering',()=>{const {Update}=fixture();assert.equal(Update.newer('2.2.3','2.2.4-preview.1'),false);assert.equal(Update.newer('2.2.3-preview.9','2.2.3-preview.10'),true);assert.equal(Update.newer('2.2.3-rc.9','2.2.3'),true);assert.equal(Update.newer('2.2.3','2.2.3'),false);assert.equal(Update.newer('2.2.3','junk'),false);});
test('check never installs; explicit update uses the current Test context, not a production package ID',async()=>{const f=fixture();await f.u.check(f.ctx,f.current);assert.equal(f.u.state.phase,'available');assert.equal(f.opened(),0);await f.u.install(f.ctx,f.current);assert.equal(f.opened(),1);assert.equal(f.u.state.phase,'available');assert.match(f.u.state.message,/系统升级窗口/);assert.doesNotMatch(f.u.state.message,/更新成功/);});
test('cancelled/background checks and older builds cannot offer an update',async()=>{const f=fixture();let resolve;f.pending(new Promise(r=>resolve=r));const pending=f.u.check(f.ctx,f.current);f.u.cancel();resolve({updateAvailable:1,versionCode:121,versionName:'2.2.4'});await pending;assert.equal(f.u.state.phase,'idle');f.pending(null);f.set({updateAvailable:1,versionCode:119,versionName:'2.2.4'});await f.u.check(f.ctx,f.current);assert.equal(f.u.state.phase,'unavailable');await f.u.install(f.ctx,f.current);assert.equal(f.opened(),0);});

test('Harmony update hints share direct/cloud dedupe, survive restart and honor skip/channel',async()=>{
 const f=fixture(),notice=new f.Notice('2.2.3-preview.1');await notice.init({});
 const row=version=>({version,size:123,sha256:'a'.repeat(64),notes:'Changes',prerelease:version.includes('-')});
 const direct=v=>({schema:1,platform:'HarmonyOS',releases:[row(v)]}),cloud=v=>({schema:1,releases:[row('9.0.0')],platforms:{HarmonyOS:[row(v)]}});
 await notice.receive(direct('2.2.3-preview.2'));assert.equal(notice.pending().version,'2.2.3-preview.2');await notice.shown(notice.pending());
 await notice.receive(cloud('2.2.3-preview.2'));assert.equal(notice.pending(),null);
 await notice.receive(cloud('2.2.3-preview.3'));assert.equal(notice.pending().version,'2.2.3-preview.3');await notice.skip(notice.pending());
 const reopened=new f.Notice('2.2.3-preview.1');await reopened.init({});assert.equal(reopened.pending(),null);
 await notice.receive(direct('2.2.3-preview.2'));assert.equal(notice.latest().version,'2.2.3-preview.3');
 await notice.enable(false);await notice.receive(direct('2.2.3-preview.4'));assert.equal(notice.pending(),null);
 await notice.enable(true);await notice.receive(direct('2.2.3-preview.4'));assert.equal(notice.pending().version,'2.2.3-preview.4');
 assert.equal(f.Notice.select(direct('2.2.4-preview.1'),'2.2.3'),null);
 assert.equal(f.Notice.select({...direct('2.2.4'),platform:'Android'},'2.2.3'),null);
 assert.equal(f.Notice.select({schema:1,platform:'HarmonyOS',releases:[{...row('2.2.4'),sha256:'invalid'}]},'2.2.3'),null);
});
