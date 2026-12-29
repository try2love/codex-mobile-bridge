'use strict';

// Match native tool identities, never translated titles, command text or output.
// Provider-scoped aliases cannot turn an arbitrary MCP tool named "Read" into a file read.
const ChatActivityIcons=(()=>{
  const aliases={
    claude:{Read:'file-read',Glob:'file-search',Grep:'text-search',LS:'directory',Write:'file-edit',Edit:'file-edit',MultiEdit:'file-edit',NotebookEdit:'file-edit',Bash:'command',Task:'agent',Agent:'agent',SendMessage:'agent-message',TaskOutput:'tool-output',TaskStop:'agent',TodoWrite:'plan',TaskCreate:'plan',TaskUpdate:'plan',TaskList:'plan',TaskGet:'plan',EnterPlanMode:'plan',ExitPlanMode:'plan',AskUserQuestion:'question',Skill:'skill',WebFetch:'web-read',WebSearch:'web-search'},
    deepseek:{read:'file-read',read_image:'image',glob:'file-search',grep:'text-search',write:'file-edit',edit:'file-edit',apply_patch:'file-diff',bash:'command',pwsh:'command',ask_user_question:'question',todo_write:'plan',skill:'skill',web_fetch:'web-read',web_search:'web-search',terminal_open:'command',terminal_send:'terminal-input',terminal_read:'tool-output',terminal_signal:'command',terminal_close:'command',terminal_list:'command',job_output:'tool-output',job_list:'plan',schedule_create:'schedule',schedule_list:'schedule',schedule_view:'schedule',schedule_edit:'schedule',create_goal:'plan',get_goal:'plan',update_goal:'plan',send_message:'agent-message',interrupt_agent:'agent'},
    zcode:{Read:'file-read',Glob:'file-search',Grep:'text-search',Write:'file-edit',Edit:'file-edit',Bash:'command',Agent:'agent',TodoRead:'plan',TodoWrite:'plan',Skill:'skill',AskUserQuestion:'question'},
    antigravity:{run_command:'command',read_file:'file-read',view_file:'file-read',edit_file:'file-edit',replace_file_content:'file-edit',multi_replace_file_content:'file-edit',write_file:'file-edit',write_to_file:'file-edit',update_focus:'focus',update_steps:'plan',enter_plan_mode:'plan',exit_plan_mode:'plan',swarm:'collaboration',post_message:'board-write',read_board:'board-read',swarm_wait:'wait',invoke_subagent:'agent',send_message:'agent-message',schedule:'schedule',manage_task:'plan',search_web:'web-search',call_mcp_tool:'extension',search_marketplace:'web-search',list_plugin_accounts:'extension',ask_question:'question'},
    codex:{exec_command:'command',write_stdin:'terminal-input',wait:'wait',view_image:'image',update_plan:'plan',spawn_agent:'agent',send_message:'agent-message',resume_agent:'agent',close_agent:'agent',request_user_input:'question',request_user_input_async:'question',apply_patch:'file-diff'},
  };
  const kinds={reasoning:'reasoning',contextCompaction:'compact',fileChange:'file-diff',FileChange:'file-diff',imageView:'image',ImageView:'image',imageGeneration:'image-generate',webSearch:'web-search',collabAgentToolCall:'collaboration',subAgentActivity:'agent','todo/write':'plan',context:'context'};
  function classify(row,provider=''){
    const icons=typeof window==='undefined'?require('../../shared/process-icons.js').icons:window.BridgeProcessIcons.icons;
    if(row.activityType&&Object.hasOwn(icons,row.activityType))return row.activityType;
    if(row.agentEvent)return 'agent';
    if(row.fileSummary||row.role==='fileChanges')return 'file-diff';
    if(row.role==='reasoning')return 'reasoning';
    if(row.interaction==='response')return 'question';
    if(row.kind==='commandExecution'){
      const actions=Array.isArray(row.commandActions)?row.commandActions.map(action=>action?.type):null;
      const types={read:'file-read',listFiles:'directory',search:'text-search'};
      if(Array.isArray(actions)&&actions.length&&actions.every(type=>type===actions[0])&&Object.hasOwn(types,actions[0]))return types[actions[0]];
      return 'command';
    }
    if(Object.hasOwn(kinds,row.kind))return kinds[row.kind];
    const name=typeof row.toolName==='string'?row.toolName:'';
    if(row.kind==='mcpToolCall'||/^mcp(?:__|\.)/.test(name))return 'extension';
    const names=aliases[provider];
    if(names&&Object.hasOwn(names,name))return names[name];
    if(row.activityFiles?.length)return 'file-diff';
    if(row.kind==='tool/result'||row.activityInputLength===0&&row.activityOutputOffset===0&&!name)return 'tool-output';
    return 'tool';
  }
  return {classify};
})();
if(typeof module!=='undefined')module.exports=ChatActivityIcons;
