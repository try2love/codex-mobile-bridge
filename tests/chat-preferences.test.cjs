'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const preferences=require('../web/features/settings/chat-preferences.js'),appearance=require('../web/features/settings/presentation.js');
test('legacy appearance migrates without resetting font, spacing or list preferences',()=>{
  const value=appearance.normalize({fontSize:23,codeSize:18,density:'compact',listFontSize:20,showToolImages:false});
  for(const layout of ['narrow','wide'])assert.equal(preferences.resolve(value,layout).fontSize,23);
  assert.equal(value.listFontSize,20);assert.equal(value.showToolImages,false);
  assert.equal(value.chatLayouts.narrow.workspaceMode,'auto');assert.equal(value.chatLayouts.wide.workspaceMode,'pinned');
});
test('layout overrides round trip independently and invalid values cannot hide unknown actions',()=>{
  const value=appearance.normalize({chatLayouts:{narrow:{fontSize:19,actionOrder:['time','time','delete','copy'],hiddenActions:['delete','quote'],processHeight:100},wide:{fontSize:24,workspaceMode:'auto'}}});
  assert.equal(value.chatLayouts.narrow.fontSize,19);assert.equal(value.chatLayouts.wide.fontSize,24);
  assert.deepEqual(value.chatLayouts.narrow.actionOrder,['time','copy','quote','speak','edit','fork','revert']);assert.deepEqual(value.chatLayouts.narrow.hiddenActions,['quote']);
  assert.equal(value.chatLayouts.narrow.processHeight,35);assert.deepEqual(appearance.normalize(JSON.parse(JSON.stringify(value))),value);
});
test('process spacing inherits by default and zero is an independent layout override',()=>{
  const saved=appearance.normalize({chatLayouts:{narrow:{processGap:0},wide:{processGap:24}}});
  assert.equal(saved.chatLayouts.narrow.processGap,0);
  assert.equal(saved.chatLayouts.wide.processGap,24);
  for(const processGap of [undefined,-1,25,1.5,'0'])assert.equal(preferences.normalize({processGap},'narrow').processGap,null);
  assert.deepEqual(appearance.normalize(JSON.parse(JSON.stringify(saved))),saved);
});
test('undo fits before trailing timestamps and respects saved ordering and visibility',()=>{
  const layout=preferences.normalize({actionOrder:['quote','copy','edit','fork','time']},'narrow');
  assert.deepEqual(layout.actionOrder,['quote','speak','copy','edit','fork','revert','time']);
  const stored={...layout,actionOrder:['speak','revert','quote','time','copy','edit','fork'],hiddenActions:['revert','speak']};
  assert.deepEqual(preferences.normalize(stored,'narrow'),stored);
});
test('completed process group expansion is opt in and survives shared appearance serialization',()=>{
  for(const input of [undefined,null,0,1,'true',false])assert.equal(preferences.normalize({expandProcessGroups:input},'narrow').expandProcessGroups,false);
  const value=appearance.normalize({chatLayouts:{narrow:{expandProcessGroups:true}}});
  assert.equal(value.chatLayouts.narrow.expandProcessGroups,true);assert.equal(value.chatLayouts.wide.expandProcessGroups,false);
  assert.deepEqual(appearance.normalize(JSON.parse(JSON.stringify(value))),value);
});
test('legacy process choices and new per-phase preferences round trip without mixing layouts',()=>{
  for(const processDefault of ['auto','open','closed','running','completed']){
    const value=preferences.layouts({narrow:{processDefault,expandProcessGroups:true}});
    assert.equal(value.narrow.processDefault,processDefault);
    assert.equal(value.narrow.runningGroupsOpen,true);assert.equal(value.narrow.expandProcessGroups,true);
    assert.equal(value.narrow.runningDetails,'closed');assert.equal(value.narrow.completedDetailsOpen,false);
    assert.deepEqual(value.wide,preferences.defaults('wide'));
  }
  const layouts=preferences.layouts({wide:{runningDetails:'active',completedDetailsOpen:true,outputOpen:false},
    narrow:{runningGroupsOpen:false,runningDetails:'open',inputOpen:false}});
  assert.deepEqual(appearance.normalize({chatLayouts:JSON.parse(JSON.stringify(layouts))}).chatLayouts,layouts);
  assert.deepEqual(preferences.normalize({runningGroupsOpen:0,processDefault:null,runningDetails:true,completedDetailsOpen:'true'},'narrow'),preferences.defaults('narrow'));
});
