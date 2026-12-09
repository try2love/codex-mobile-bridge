'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const {icons}=require('../web/shared/process-icons.js');
const {classify}=require('../web/features/chat/activity-icons.js');
test('the approved semantic artwork is exported without drift',()=>{
  assert.equal(Object.keys(icons).length,37);
  assert.deepEqual(Object.values(icons).map(icon=>icon.number),Array.from({length:37},(_,i)=>i+1));
  require('node:child_process').execFileSync(process.execPath,['scripts/export-process-icons.cjs','--check'],{cwd:require('node:path').resolve(__dirname,'..')});
});
test('native operation evidence wins over the tool name and returned images',()=>{
  for(const activityType of Object.keys(icons))assert.equal(classify({activityType,toolName:'Bash'},'claude'),activityType);
  assert.equal(classify({kind:'webSearch',attachments:[{type:'image'}]},'codex'),'web-search');
  assert.equal(classify({kind:'imageGeneration',attachments:[{type:'image'}]},'codex'),'image-generate');
  assert.equal(classify({kind:'fileChange',activityType:'file-delete'},'codex'),'file-delete');
  assert.equal(classify({toolName:'Write'},'claude'),'file-edit','Write can overwrite an existing file');
});
test('tool matching is scoped and does not infer semantics from content',()=>{
  assert.equal(classify({toolName:'Read'},'claude'),'file-read');
  assert.equal(classify({toolName:'Read'},'unknown'),'tool');
  assert.equal(classify({kind:'mcpToolCall',toolName:'Read'},'claude'),'extension');
  assert.equal(classify({toolName:'mcp__untrusted__Read'},'claude'),'extension');
  assert.equal(classify({toolName:'future_tool',title:'Read',text:'rm -rf /fixture',attachments:[{type:'image'}]},'claude'),'tool');
  assert.equal(classify({activityType:'constructor'},'claude'),'tool');
});
test('native command parser actions must agree before specializing an icon',()=>{
  for(const [action,icon] of [['read','file-read'],['listFiles','directory'],['search','text-search']])assert.equal(classify({kind:'commandExecution',commandActions:[{type:action},{type:action}]}),icon);
  for(const commandActions of [[],['unknown'],['read','search'],['read','unknown']])assert.equal(classify({kind:'commandExecution',commandActions:commandActions.map(type=>({type})),text:'read file'}),'command');
});
test('associated results retain the originating tool while unassociated output stays distinct',()=>{
  assert.equal(classify({kind:'tool/result',toolName:'Read',activityInputLength:0,activityOutputOffset:0},'claude'),'file-read');
  assert.equal(classify({kind:'tool/result',activityInputLength:0,activityOutputOffset:0},'deepseek'),'tool-output');
  assert.equal(classify({toolName:'unknown_result',activityInputLength:0,activityOutputOffset:0},'claude'),'tool');
});

test('DSH uses its native lower-case identities, including terminal and scheduled work',()=>{
 for(const [toolName,icon] of Object.entries({read:'file-read',read_image:'image',web_search:'web-search',web_fetch:'web-read',todo_write:'plan',terminal_send:'terminal-input',terminal_read:'tool-output',job_output:'tool-output',schedule_create:'schedule'}))assert.equal(classify({toolName},'deepseek'),icon);
 assert.equal(classify({toolName:'Read'},'deepseek'),'tool');
});

test('ZCode maps confirmed native metadata and leaves unverified aliases unknown',()=>{
 for(const [toolName,icon] of Object.entries({Read:'file-read',Agent:'agent',TodoRead:'plan',TodoWrite:'plan',Skill:'skill',Bash:'command',AskUserQuestion:'question'}))assert.equal(classify({toolName},'zcode'),icon);
 assert.equal(classify({toolName:'Task'},'zcode'),'tool');
});
