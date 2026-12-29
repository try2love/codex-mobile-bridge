'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const read = name => fs.readFileSync(path.join(__dirname, '../..', name), 'utf8');
const swift = read('mobile/ios/BridgePreview/LiveActivityController.swift');
const snapshot = swift.split('static let snapshot = #"""')[1].split('"""#')[0].trim();
const dates = read('web/features/chat/activity.js').split('function chatListTime')[0];

function create() {
  const app = {hidden:false};
  const meta = {id:'a', connected:true, status:'active', title:'Design review', requests:[]};
  const rows = new Map([
    ['new', {row:{turnId:'two', order:20, turnStartedAt:1700184000000, turnStatus:'inProgress', text:'private'}}],
    ['old', {row:{turnId:'one', order:1, turnStartedAt:1700180000000, turnStatus:'completed'}}]
  ]);
  const c = vm.createContext({
    window:{}, document:{getElementById:()=>app}, currentHost:'remote-ssh-discovered:fixture', currentId:'a',
    clientNavigation:{provider:'codex'}, isCodexClient:id=>id==='codex', visibleChat:()=>true,
    chatTimeline:{meta, rows}
  });
  vm.runInContext(dates, c);
  return {c, meta, rows, app, read:()=>JSON.parse(JSON.stringify(vm.runInContext(snapshot, c)))};
}

test('iOS reads only metadata for the active turn, including folded process rows', () => {
  const {meta, rows, read} = create();
  assert.deepEqual(read(), {host:'remote-ssh-discovered:fixture', thread:'a', title:'Design review',
    phase:'running', turn:'two', start:'1700184000000', end:''});
  meta.requests = [{body:'private'}];
  assert.equal(read().phase,'waiting');
  meta.requests = [];
  rows.get('new').row.turnStatus = 'completed';
  assert.equal(read().start,'');
  meta.status = 'idle';
  for (const [status, phase] of [['completed','ended'],['interrupted','interrupted'],['failed','failed']]) {
    rows.get('new').row.turnStatus = status;
    assert.equal(read().phase, phase);
  }
  rows.get('new').row.turnCompletionKnown = false;
  assert.equal(read().phase,'ready');
});

test('iOS skips disconnected, cached, hidden and mismatched chat snapshots', () => {
  for (const disable of [
    ({c})=>c.document.hidden = true, ({c})=>c.window.OfflineChatReader = {enabled:true},
    ({c})=>c.window.BridgeOfflineReads = {active:()=>true}, ({app})=>app.hidden = true,
    ({c})=>c.window.BridgeChatForeground = false, ({c})=>c.visibleChat = ()=>null,
    ({c})=>c.chatTimeline.cached = true, ({meta})=>meta.loadingHistory = true,
    ({meta})=>meta.connected = false, ({meta})=>meta.id = 'b'
  ]) {
    const fixture = create();
    disable(fixture);
    assert.equal(fixture.read(),null,String(disable));
  }
});

test('iOS uses the visible desktop provider even with a retained Codex detail', () => {
  const {c,read} = create();
  c.clientNavigation.provider = 'claude';
  c.desktopSessions = {
    provider:'claude', sid:'non-uuid', visibleActivity:()=>true, freshDetail:true,
    state:{id:'non-uuid', title:'Document', status:'active'},
    lastMessages:[{turnId:'t',turnStatus:'inProgress',turnStartedAt:'2026-03-02T01:00:00Z'}]
  };
  assert.deepEqual(read(), {host:'desktop:claude',thread:'non-uuid',title:'Document',phase:'running',
    turn:'t',start:String(Date.parse('2026-03-02T01:00:00Z')),end:''});
  c.desktopSessions.freshDetail = false;
  assert.equal(read(),null);
});
