#!/usr/bin/env node
'use strict';

// Deterministic stream-json peer for a disposable profile. No model service.
const assert = require('node:assert/strict');
const {randomUUID} = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const readline = require('node:readline');
const id = process.argv[process.argv.indexOf('--resume') + 1];
assert.match(id, /^[0-9a-f-]{36}$/);
const log = path.join(process.env.CLAUDE_CONFIG_DIR, 'projects', 'suggestions', id + '.jsonl');
const emit = value => process.stdout.write(JSON.stringify({session_id:id, ...value}) + '\n');
const save = value => fs.appendFileSync(log, JSON.stringify({sessionId:id, cwd:process.cwd(), ...value}) + '\n');
readline.createInterface({input:process.stdin}).on('line', line => {
  const row = JSON.parse(line);
  if (row.type === 'control_request') {
    assert.equal(row.request.subtype, 'initialize');
    const registry = path.join(process.env.CLAUDE_CONFIG_DIR, 'sessions');
    fs.mkdirSync(registry, {recursive:true});
    const stat = fs.readFileSync('/proc/self/stat', 'utf8');
    const procStart = stat.slice(stat.lastIndexOf(')') + 1).trim().split(/\s+/)[19];
    const pidDomain = 'linux:' + fs.readFileSync('/etc/machine-id', 'utf8').trim() + ':' + fs.readlinkSync('/proc/self/ns/pid');
    fs.writeFileSync(path.join(registry, process.pid + '.json'), JSON.stringify({
      sessionId:id, cwd:process.cwd(), pid:process.pid, procStart, pidDomain
    }));
    emit({type:'control_response', response:{subtype:'success', request_id:row.request_id,
      pending_permission_requests:[], pending_user_dialog_requests:[], response:{
        pid:process.pid, current_permission_mode:'default', session_state:'idle',
        claude_code_version:'2.1.358', models:[],
        work_in_flight:{busy:false, background_tasks:0, session_crons:0}
      }}});
    return;
  }
  assert.equal(row.type, 'user');
  assert.equal(row.message.content[0].text, 'Read the plan');
  save({...row, uuid:randomUUID(), permissionMode:'default'});
  const answer = {type:'assistant', uuid:randomUUID(), message:{role:'assistant', content:'Plan read', stop_reason:'end_turn'}};
  save(answer);
  emit(answer);
  emit({type:'result', subtype:'success', is_error:false});
  emit({type:'prompt_suggestion', suggestion:'Check the next step'});
});
