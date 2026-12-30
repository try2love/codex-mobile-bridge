'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
const root=path.resolve(__dirname,'../..');
const android=fs.readFileSync(path.join(root,'mobile/android/src/io/github/try2love/codexbridge/MainActivity.java'),'utf8');
const ios=fs.readFileSync(path.join(root,'mobile/ios/BridgePreview/App.swift'),'utf8');
function method(source,signature){const start=source.indexOf(signature);assert.ok(start>=0);const open=source.indexOf('{',start);let depth=1,end=open+1;for(;depth;end++){if(source[end]==='{')depth++;if(source[end]==='}')depth--;}return source.slice(open+1,end-1);}
function fixture(){
 const pending=new Map(),calls=[],web={},scope={generation:4,web,connectionDeadline:null,hideEntryProgress:()=>calls.push(['hide-progress']),View:{VISIBLE:0},L:value=>value,status:{setVisibility:value=>calls.push(['visible',value]),setText:value=>calls.push(['text',value])},showConnectionError:(url,automatic)=>calls.push(['error',url,automatic]),recoverConnection:url=>calls.push(['recover',url])};
 scope.homeHandler={postDelayed:(fn,ms)=>pending.set(fn,ms),removeCallbacks:fn=>pending.delete(fn)};
 vm.createContext(scope);
 vm.runInContext('function cancelConnectionDeadline(){'+method(android,'void cancelConnectionDeadline()')+'}\nfunction watchConnection(url,current,ticket){'+method(android,'void watchConnection(').replace('()->','()=>')+'}',scope);
 return {scope,calls,pending};
}
test('initial native connection deadline shows a retry path for a document stalled for 30 seconds',()=>{
 const f=fixture();f.scope.watchConnection('https://computer/',f.scope.web,4);
 const [[deadline,ms]]=f.pending;assert.equal(ms,30000);assert.deepEqual(f.calls,[]);
 deadline();assert.equal(f.scope.connectionDeadline,null);
 assert.deepEqual(f.calls,[['error','https://computer/',true]]);
 assert.match(method(android,'void showConnectionError('),/if\(automatic\)\{[\s\S]*pendingEntryRecovery=\(\)->recoverEntry\(address,url,current\)/);
 const retry=method(android,'private void recoverEntry(');
 assert.match(retry,/offlinePages\.list\(address,true,visible,/);
 assert.match(retry,/d==null\)recoverConnection\(url\)/);
 assert.match(retry,/!offlineBridge\.networkAvailable\(\)/);
 for(const code of [retry,method(ios,'private func recoverFailedEntry(')]){
  for(const rule of ['channelTicket','manual','pair=','login=password','moveChannel','offline'])assert.ok(code.includes(rule),rule);
 }
});
test('entry watchdog cannot update another computer, and document commit cancels its timer',()=>{
 for(const invalidate of [scope=>scope.generation++,scope=>scope.web={}]){
  const f=fixture();f.scope.watchConnection('https://old/',f.scope.web,4);const [deadline]=f.pending.keys();invalidate(f.scope);deadline();assert.deepEqual(f.calls,[]);
 }
 const f=fixture();f.scope.watchConnection('https://computer/',f.scope.web,4);f.scope.cancelConnectionDeadline();assert.equal(f.pending.size,0);assert.equal(f.scope.connectionDeadline,null);
 assert.match(method(android,'public void onPageCommitVisible('),/view==web&&!navigationFailed&&GatewayURL.sameOrigin\(target,pageOrigin\).*cancelConnectionDeadline\(\)/s);
});
test('saved homes can show cached chat early only while their original navigation is pending',()=>{
 const open=method(android,'private void openDocument('),watch=method(android,'void watchSavedEntry(');
 assert.ok(open.indexOf('saved().contains(base)')<open.indexOf('saved.add(origin)'));
 assert.ok(open.includes('grant==null&&saved().contains(base)&&url.equals((local==null?base:local)+"/")'));
 assert.match(open,/if\(savedHome\)watchSavedEntry\(base,url,web,generation\)/);
 assert.match(watch,/ticket==generation&&resumed&&web==view.*connectionDeadline==deadline.*!passwordLoginPending&&!cloudView/s);
 assert.match(watch,/watchSavedArchive\(address,pending,.*view\.stopLoading\(\).*showConnectionError/s);
 const iosOpen=method(ios,'private func connect(');
 assert.match(iosOpen,/cloud == nil && saved\.contains\(address\) && url\.absoluteString == address \+ "\/"/);
 assert.match(iosOpen,/if savedHome.*watchSavedArchive.*self\.web === web.*self\.requestedRoute == url/s);
 const androidResume=method(android,'void reconnectOffline(');
 assert.match(androidResume,/!"manual".*for\(String route:enabled\).*confirm.accept.*!address.equals\(route\)&&"manual".*connect\(destination,anchor\)/s);
 assert.match(method(ios,'private func reconnectOffline('),/resumeAllowed\(id\).*self\.offlineReader === reader.*self\.readerAddress == address/s);
});
test('saved route probes allow reading before the retry deadline and lose authority to the reader',()=>{
 const opening=method(android,'private void openComputer(String address,String suffix,boolean userRequested)');
 assert.match(opening,/targets\.contains\(address\).*"\/"\.equals\(suffix\).*watchSavedArchive/s);
 assert.match(opening,/current=\(\)->visible\.getAsBoolean\(\)&&!offlinePages\.showing\(\)/);
 assert.match(opening,/watchSavedArchive\(.*bindingUnchanged.getAsBoolean\(\).*offlinePages\.list\(address,true,visible/s);
 const paired=method(ios,'private func openComputer(');
 assert.match(paired,/targets\.contains\(address\).*url\.absoluteString == address \+ "\/".*watchSavedArchive.*web == nil.*bindingRevision == revision/s);
 const watch=method(ios,'private func watchSavedArchive(');
 assert.match(watch,/connectionDeadline === deadline.*account\.status == "valid".*archive\.hasContent.*connectionDeadline === deadline.*deadline\.perform\(\)/s);
});
test('early archive lookup yields to route success, background and changed login even after disk access starts',()=>{
 const fn=method(android,'void watchSavedArchive(').replaceAll('()->','()=>').replaceAll('pending.getAsBoolean()','pending()').replaceAll('show.run()','show()');
 for(const stage of ['show','already closed','changed during read','no history']){
  const f=fixture();let current=true,read,shown=0;
  Object.assign(f.scope,{address:'saved',pending:()=>current,show:()=>shown++,offlinePages:{whenReadable:(address,done)=>{assert.equal(address,'saved');read=done;}}});
  vm.runInContext('(function(){'+fn+'})()',f.scope);
  const [[timer,ms]]=[...f.pending];assert.equal(ms,4000);
  if(stage==='already closed')current=false;
  timer();assert.equal(!!read,stage!=='already closed');
  if(stage==='changed during read')current=false;
  if(stage!=='no history')read?.();
  assert.equal(shown,Number(stage==='show'));
 }
});
test('matching retained bindings bypass the network queue and recovery retains every identity guard',()=>{
 const entry=method(android,'void loadWithRecovery(');
 assert.match(entry,/saved==null\|\|saved.cookie\(\).equals\(before\)\)\{current.loadUrl\(url\);return;\}/);
 assert.ok(entry.indexOf('current.loadUrl(url);return;')<entry.indexOf('connectionTask=worker.submit'));
 assert.match(entry,/connectionTask=worker.submit/);
 assert.match(entry,/connectionTask.cancel\(true\)/);assert.match(entry,/ticket!=generation\|\|Thread.currentThread\(\).isInterrupted\(\)/);
 assert.match(entry,/Boolean.FALSE.equals\(existing\)/);assert.match(entry,/Boolean.TRUE.equals\(valid\)/);
 assert.match(entry,/ticket!=generation\|\|web!=current\|\|!address.equals\(origin\)\|\|!saved\(\).contains\(address\)/);
 assert.match(entry,/!before.equals\(EventClient.sessionCookie/);
 assert.match(method(android,'void clear()'),/connectionTask.cancel\(true\)/);
});
test('iOS bounds document entry, ignores stale views, and cannot load late binding recovery over an error view',()=>{
 const connect=method(ios,'private func connect('),commit=method(ios,'didCommit navigation: WKNavigation!'),load=method(ios,'private func loadNative(');
 assert.match(connect,/ticket == self.generation, self.web === web, self.connectionError == nil/);
 assert.match(connect,/\.now\(\) \+ 30/);assert.match(connect,/web.stopLoading\(\); self.showConnectionError\(status: nil\); self.recoverConnection\(\)/);
 assert.match(commit,/webView === web, connectionError == nil/);assert.match(commit,/connectionDeadline\?\.cancel\(\)/);
 assert.match(load,/guard self.web === web, connectionError == nil else \{ return \}/);
 assert.match(method(ios,'private func clear()'),/connectionDeadline\?\.cancel\(\)/);
});

test('both native failure screens offer retry, manage and return without relying on a hidden menu',()=>{
 for(const screen of [method(android,'void showConnectionError('),method(ios,'private func showConnectionError(')]){
  for(const text of ['重试','管理这台电脑','返回电脑列表'])assert.ok(screen.includes(text),text);
  assert.ok(screen.includes('openComputer('));
 }
});

test('Android keeps failure actions over generated network error pages until a new navigation succeeds',()=>{
 assert.match(method(android,'public void onReceivedError('),/navigationFailed=true/);
 assert.match(method(android,'public void onReceivedHttpError('),/navigationFailed=true/);
 assert.match(method(android,'public void onPageFinished(WebView view,String target)'),/!navigationFailed/);
 assert.match(method(android,'public void onPageStarted('),/recentDocumentFailed=target\.equals\(failedMainDocument\).*navigationFailed=recentDocumentFailed&&failedMainNavigation/);
 assert.match(method(android,'public void onReceivedHttpError('),/failedMainDocument=req\.getUrl\(\)\.toString\(\)/);
});

test('Android offline reader separates the local document from live gateway navigation',()=>{
 const directory=path.join(root,'mobile/android/src/io/github/try2love/codexbridge');
 const pages=fs.readFileSync(path.join(directory,'OfflinePages.java'),'utf8');
 const archive=fs.readFileSync(path.join(directory,'OfflineArchive.java'),'utf8');
 assert.match(method(pages,'private WebResourceResponse resource('),/getEncodedAuthority\(\).*getEncodedPath\(\).*assets\.get\(path\).*mainFrame==document.*ASSET_ROOT\+file.*403/s);
 assert.match(method(pages,'private void open('),/setAllowFileAccess\(false\).*setAllowContentAccess\(false\).*setBlockNetworkLoads\(true\)/s);
 assert.match(method(pages,'private boolean current('),/readerDocument\(item.view.getUrl\(\)\)/);
 assert.match(method(pages,'private static boolean readerDocument('),/getEncodedAuthority\(\).*getEncodedPath|path=url.getEncodedPath\(\).*getEncodedAuthority\(\)/s);
 assert.match(method(pages,'void networkChanged()'),/window\.OfflineChatReader\.recover\(\)/);
 assert.match(method(pages,'private void request('),/listing\)\{item\.sessionId="";item\.anchor=null;\}/);
 assert.match(method(pages,'void pause()'),/visibility\+\+.*View\.INVISIBLE/s);
 assert.match(method(pages,'void resume()'),/readAccount\(archive,item\).*account==null.*setVisibility\(View\.VISIBLE\)/s);
 assert.match(method(android,'void reconnectOffline('),/before\.equals\(after\).*gateway\.equals.*identity\.equals.*EventClient\.verifyOffline\(route,target\[1\].*proof\.value\.optJSONArray\("index"\)==null.*connect\(destination,anchor\)/s);
 assert.match(method(archive,'JSONObject readerSession('),/t\.asked<CAST\(\? AS INTEGER\).*t\.id<\?.*ORDER BY t\.asked DESC,t\.id DESC LIMIT/s);
});

test('Android keeps the private offline anchor out of external URL validation and requires HTTP 200 proof',()=>{
 const client=fs.readFileSync(path.join(root,'mobile/android/src/io/github/try2love/codexbridge/EventClient.java'),'utf8');
 assert.match(method(client,'static JSONObject request(String origin,String path,JSONObject body,String csrf)'),/return request\(origin,path,body,csrf,null\)/);
 assert.match(method(client,'static JSONObject request(String origin,String path,JSONObject body,String csrf,Headers headers)'),/getResponseCode\(\)!=200\)throw/);
 assert.match(method(android,'private void connect(String target,JSONObject offlineAnchor)'),/GatewayURL\.targetBase\(target\).*\?offlineAnchor=.*connectDocument\(url,target,base\)/s);
 assert.match(method(android,'public void onPageFinished(WebView view,String target)'),/target\.equals\(offlineTarget\).*epoch==documentEpoch.*GatewayURL\.isChatPage\(loaded,document\).*offlineBridge\.attach/s);
});

// Execute the production queue and probe callback without Android view adapters.
function openingRoutes(moveChannel){
 const entry=method(android,'private void openComputer(String address,String suffix,boolean userRequested)');
 const javascript=value=>value.replaceAll('progress.put(', 'progress.set(').replaceAll('url.equals(address)', 'url===address')
  .replaceAll('accepted->{', 'accepted=>{').replaceAll('current.getAsBoolean()', 'current()').replaceAll('String url=', 'const url=')
  .replaceAll('boolean started=', 'const started=').replaceAll('verified.isEmpty()', '(verified.length===0)')
  .replaceAll('verified.removeFirst()', 'verified.shift()').replaceAll('verified.contains(', 'verified.includes(')
  .replaceAll('verified.addLast(', 'verified.push(').replaceAll('attempted.contains(', 'attempted.has(')
  .replaceAll('this.run()', 'advance.run()').replaceAll('bindingUnchanged.getAsBoolean()', 'bindingUnchanged()');
 const calls=[],scope={progress:new Map(),loginRequired:new Set(),incomplete:new Set(),verified:[],attempted:new Set(),render:{run(){}},moved:[false],address:'https://saved.example',suffix:'/#chat',d:{},current:()=>true,bindingUnchanged:()=>true,
  connect:value=>calls.push(['connect',value]),moveChannel:(...args)=>{calls.push(['move',args[2]]);return moveChannel(...args);}};
 vm.createContext(scope);
 vm.runInContext('const advance={run(){'+javascript(method(entry,'public void run()'))+'}};function sample(url,ms,select){'+javascript(method(entry,'(url,ms,select)->'))+'}',scope);
 return {scope,calls};
}

test('initial route selection continues after the first verified route cannot use its saved binding',()=>{
 const {scope,calls}=openingRoutes(()=>false);
 scope.sample('https://conflicted.example',12,true);scope.sample('https://saved.example',40,false);
 assert.deepEqual(calls,[['move','https://conflicted.example'],['connect','https://saved.example/#chat']]);
 assert.deepEqual([...scope.loginRequired],['https://conflicted.example']);
});

test('password recovery is reachable before probe completion and is not hijacked by native auth recovery',()=>{
 for(const signature of ['private void openComputer(String address,String suffix,boolean userRequested)','void showConnectionError(','void gatewayMenu(']){
  assert.match(method(android,signature),/使用密码登录/);
 }
 const menu=method(android,'void gatewayMenu('),connectedMenu=menu.slice(menu.indexOf('menu.separator();'));
 assert.doesNotMatch(connectedMenu,/使用密码登录/);
 assert.match(method(android,'private void openDocument('),/passwordLoginPending="login=password"\.equals/);
 assert.match(method(android,'private void openDocument('),/if\(directBase!=null\|\|cloudView\|\|passwordLoginPending\)web.loadUrl\(url\);else loadWithRecovery/);
 assert.match(method(android,'void rememberConnection()'),/^\s*if\(passwordLoginPending\)return/);
 assert.match(method(android,'private boolean checkChannels(String requested,boolean failure,String reason)'),/if\(passwordLoginPending\)return true/);
 assert.match(android,/codexbridge-auth-lost:[^]*?if\(!cloudView&&!passwordLoginPending/);
 assert.match(android,/codexbridge-session:[^]*?passwordLoginPending=false;authLossAttempted=false/);
});

test('initial route selection queues other proven candidates while a cookie write is in flight',()=>{
 const {scope,calls}=openingRoutes(()=>true);
 scope.sample('https://unreachable.example',-1,false);scope.sample('https://working.example',12,true);scope.sample('https://saved.example',40,false);
 assert.deepEqual(calls,[['move','https://working.example']]);
 assert.deepEqual([...scope.verified],['https://saved.example']);
});

test('an asynchronous cookie failure immediately advances a candidate whose proof already arrived',()=>{
 let completion;const {scope,calls}=openingRoutes((a,d,url,requested,opening,current,failure,settled)=>{completion=settled;return true;});
 scope.sample('https://failed-write.example',12,true);scope.sample('https://saved.example',40,false);completion(false);
 assert.deepEqual([...scope.incomplete],['https://failed-write.example']);
 assert.deepEqual(calls,[['move','https://failed-write.example'],['connect','https://saved.example/#chat']]);
});

test('failed candidates are tried once and an obsolete page cannot advance its queue',()=>{
 const pending=[];const {scope,calls}=openingRoutes((a,d,url,requested,opening,current,failure,settled)=>{pending.push(settled);return true;});
 scope.sample('https://first.example',12,true);scope.sample('https://second.example',40,false);scope.sample('https://first.example',12,false);
 pending.shift()(false);assert.deepEqual(calls,[['move','https://first.example'],['move','https://second.example']]);
 scope.sample('https://first.example',12,false);scope.sample('https://saved.example',50,false);scope.current=()=>false;pending.shift()(false);
 assert.equal(calls.length,2);assert.deepEqual([...scope.attempted],['https://first.example','https://second.example']);
});

test('queued route proofs cannot authorize a newer login root',()=>{
 let completion;const {scope,calls}=openingRoutes((a,d,url,requested,opening,current,failure,settled)=>{completion=settled;return true;});
 scope.sample('https://first.example',12,true);scope.sample('https://second.example',40,false);scope.bindingUnchanged=()=>false;completion(false);
 assert.deepEqual(calls,[['move','https://first.example']]);
 assert.deepEqual([...scope.incomplete],['https://first.example','https://second.example']);
 assert.equal(scope.verified.length,0);
});
