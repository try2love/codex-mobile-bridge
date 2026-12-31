'use strict';
// Canonical process artwork. Standalone SVGs are exported by scripts/export-process-icons.cjs.
(() => {
  const icons={
    "process": {number:1,label:"过程汇总",path:"M3 6l9-4 9 4-9 4zM3 12l9 4 9-4M3 18l9 4 9-4"},
    "reasoning": {number:2,label:"思考摘要",path:"M9 18h6m-6 3h6M8 15a7 7 0 1 1 8 0l-1 3H9z"},
    "plan": {number:3,label:"计划与待办",path:"m3 6 2 2 3-4M11 6h10m-18 8 2 2 3-4M11 14h10M11 21h10M4 21h2"},
    "focus": {number:4,label:"当前目标",path:"M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0M17 12a5 5 0 1 1-10 0 5 5 0 0 1 10 0M12 11v2"},
    "file-read": {number:5,label:"读取文件",path:"M14 3H5v18h14V8zm0 0v5h5M8 12h8M8 16h6"},
    "directory": {number:6,label:"浏览目录",path:"M3 7V4h6l3 3h9v3M3 7v13h16l3-10H7L3 20"},
    "file-search": {number:7,label:"查找文件",path:"M3 18V5h6l3 3h9v3M3 18h5M18 16a4 4 0 1 1-8 0 4 4 0 0 1 8 0m-1 3 4 3"},
    "text-search": {number:8,label:"搜索代码与文本",path:"M3 5h17M3 10h8M3 15h5M3 20h7M19 15a4 4 0 1 1-8 0 4 4 0 0 1 8 0m-1 3 4 4"},
    "file-create": {number:9,label:"创建文件",path:"M14 3H5v18h14V8zm0 0v5h5M8 14h8m-4-4v8"},
    "file-edit": {number:10,label:"编辑文件",path:"M12 3H5v18h7M16 3h3v4M12 14l7-7 3 3-7 7-4 1zm5-5 3 3"},
    "file-delete": {number:11,label:"删除文件",path:"M14 3H5v18h14V8zm0 0v5h5M8 14h8"},
    "file-move": {number:12,label:"移动或重命名",path:"M14 3H5v18h5M14 3v5h5M14 3l5 5v3M11 16h11m-4-4 4 4-4 4"},
    "file-diff": {number:13,label:"文件变更汇总",path:"M6 3h11v3M3 6h14v16H3zM7 12h6m-3-3v6M7 18h6M20 8v11"},
    "command": {number:14,label:"执行命令",path:"M3 4h18v16H3zM6 8l4 4-4 4M13 16h5"},
    "terminal-input": {number:15,label:"向终端输入",path:"M3 5h18v15H3zM17 9v5H7m3-3-3 3 3 3"},
    "wait": {number:16,label:"等待任务",path:"M6 3h12M6 21h12M7 3v4l5 5-5 5v4M17 3v4l-5 5 5 5v4M9 18h6"},
    "tool-output": {number:17,label:"独立工具输出",path:"M14 3H5v7M14 3v5h5M14 3l5 5v13H5v-4M2 13h10m-3-3 3 3-3 3"},
    "schedule": {number:18,label:"定时任务",path:"M3 6h17v6M3 6v15h8M3 10h17M7 3v5M16 3v5M22 18a5 5 0 1 1-10 0 5 5 0 0 1 10 0M17 15v3l2 1"},
    "web-search": {number:19,label:"网页搜索",path:"M16 4a9 9 0 1 0-8 17M3 8h15M3 14h7M12 3C8 7 8 13 10 17M12 3c1 2 2 3 2 5M20 15a4 4 0 1 1-8 0 4 4 0 0 1 8 0m-1 3 3 3"},
    "web-read": {number:20,label:"读取网页",path:"M3 4h18v16H3zM3 8h18M6 12h6M6 16h11M6 6h.01M9 6h.01"},
    "browser": {number:21,label:"浏览器交互",path:"M3 4h18v10M3 4v16h7M3 8h18M12 11l8 5-4 1-2 4z"},
    "computer": {number:22,label:"电脑界面操作",path:"M3 3h18v12H3zM8 21h5M10 15v6M14 12l8 5-4 1-2 4z"},
    "image": {number:23,label:"查看图片",path:"M3 4h18v16H3zM3 16l5-5 5 5 3-3 5 5M9 8a1 1 0 1 1-2 0 1 1 0 0 1 2 0"},
    "image-generate": {number:24,label:"生成图片",path:"M3 5h11M3 5v15h18v-8M3 16l5-5 5 5 3-3 5 5M18 2l1.5 3.5L23 7l-3.5 1.5L18 12l-1.5-3.5L13 7l3.5-1.5z"},
    "agent": {number:25,label:"调用子 Agent",path:"M12 3 21 12 12 21 3 12zM12 7l5 5-5 5-5-5z"},
    "collaboration": {number:26,label:"多 Agent 协作",path:"M10 5a3 3 0 1 1-6 0 3 3 0 0 1 6 0M21 5a3 3 0 1 1-6 0 3 3 0 0 1 6 0M15 19a3 3 0 1 1-6 0 3 3 0 0 1 6 0M8 8l3 8M17 8l-4 8M10 5h5"},
    "agent-message": {number:27,label:"发送协作消息",path:"M3 4h18v12H9l-6 4zM7 10h10m-3-3 3 3-3 3"},
    "board-read": {number:28,label:"读取协作公告",path:"M3 4h18v14H3zM8 18l-3 4M16 18l3 4M7 8h10M7 12h7"},
    "board-write": {number:29,label:"发布协作公告",path:"M3 4h18v6M3 4v14h8M8 18l-3 4M13 13l6-6 3 3-6 6-4 1zm4-4 3 3"},
    "context": {number:30,label:"上下文与系统信息",path:"M8 3h12v15M4 7h12v14H4zM7 11h6M7 15h6M7 18h4"},
    "compact": {number:31,label:"上下文压缩",path:"M3 3l6 6M4 9h5V4M21 3l-6 6m0-5v5h5M3 21l6-6m-5 0h5v5M21 21l-6-6m0 5v-5h5"},
    "checkpoint": {number:32,label:"检查点",path:"M6 3h12v18l-6-4-6 4z"},
    "skill": {number:33,label:"读取或使用 Skill",path:"M3 4c3-1 6-1 9 1 3-2 6-2 9-1v15c-3-1-6-1-9 1-3-2-6-2-9-1zM12 5v15M6 8h3M15 8h3"},
    "extension": {number:34,label:"扩展服务工具",path:"M8 3v5M16 3v5M6 8h12v4a6 6 0 0 1-12 0zM12 18v4"},
    "tool": {number:35,label:"未识别工具",path:"M17 3a6 6 0 0 0-7.7 7.7l-6 6a2.1 2.1 0 0 0 3 3l6-6A6 6 0 0 0 20 6l-4 4-3-3 4-4z"},
    "question": {number:36,label:"请求用户回答",path:"M3 4h18v13H9l-6 4zM9 8a3 3 0 0 1 6 0c0 2-3 2-3 4M12 15h.01"},
    "permission": {number:37,label:"请求操作权限",path:"M12 2l9 4v6c0 5-9 10-9 10S3 17 3 12V6zM14 10a2 2 0 1 1-4 0 2 2 0 0 1 4 0M12 12v4"},
  };
  function create(name){
    const key=Object.hasOwn(icons,name)?name:'tool';
    const svg=document.createElementNS('http://www.w3.org/2000/svg','svg');
    for(const [name,value] of Object.entries({viewBox:'0 0 24 24',fill:'none',stroke:'currentColor','stroke-width':'1.6','stroke-linecap':'round','stroke-linejoin':'round','aria-hidden':'true'}))svg.setAttribute(name,value);
    svg.classList.add('chat-process-icon');svg.dataset.processIcon=key;
    const path=document.createElementNS(svg.namespaceURI,'path');path.setAttribute('d',icons[key].path);svg.append(path);return svg;
  }
  const agentShapes=['M12 3 21 12 12 21 3 12zM12 7l5 5-5 5-5-5z','M7 3h10l5 9-5 9H7l-5-9zM7 3l5 9-5 9m10-18-5 9 5 9M2 12h20','M4 4h16v16H4zM4 4l16 16M20 4 4 20M12 4v16M4 12h16','M12 2 22 18H2zM12 8l6 10M12 8 6 18M2 18l10-4 10 4'];
  function agentSymbol(agent){
    const identity=agent.id||agent.threadId||agent.name||agent.title||'';
    let hash=0;
    for(const char of identity)hash=(hash*31+char.codePointAt(0))>>>0;
    const svg=create('agent');
    svg.classList.add('chat-agent-symbol');
    svg.querySelector('path').setAttribute('d',agentShapes[hash%agentShapes.length]);
    return svg;
  }
  const api={icons,create,agentSymbol};
  if(typeof module!=='undefined')module.exports=api;
  if(typeof window!=='undefined')window.BridgeProcessIcons=api;
})();
