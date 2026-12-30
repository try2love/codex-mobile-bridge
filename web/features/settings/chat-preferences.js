'use strict';

// Layout preferences live inside bridge-appearance so native backups keep them.
const ChatPreferences=(()=>{
  const actions=['copy','quote','speak','edit','fork','revert','time'],tools=['files','terminal','git','sideChat','agents'];
  const number=(value,min,max,fallback)=>Number.isInteger(value)&&value>=min&&value<=max?value:fallback;
  const choice=(value,values,fallback)=>values.includes(value)?value:fallback;
  const order=(value,allowed)=>[...new Set([...(Array.isArray(value)?value:[]),...allowed])].filter(id=>allowed.includes(id));
  function defaults(layout){return {fontSize:null,metaSize:null,codeSize:null,density:null,bubblePadding:null,processGap:null,actionStyle:'icons',iconSize:18,userAlign:'end',assistantAlign:'start',actionOrder:[...actions],hiddenActions:[],workspaceMode:layout==='narrow'?'auto':'pinned',toolOrder:[...tools],
    processHeight:layout==='narrow'?35:0,processDefault:'auto',runningGroupsOpen:true,expandProcessGroups:false,
    runningDetails:'closed',completedDetailsOpen:false,inputOpen:true,outputOpen:true,codeWrap:true};}
  function normalize(value,layout){
    value=value&&typeof value==='object'?value:{};const d=defaults(layout);
    const addSpeaker=Array.isArray(value.actionOrder)&&!value.actionOrder.includes('speak');
    const actionOrder=order(value.actionOrder,addSpeaker?actions.filter(id=>id!=='speak'):actions);
    if(Array.isArray(value.actionOrder)&&!value.actionOrder.includes('revert')&&actionOrder.at(-2)==='time'){
      actionOrder.splice(-2,2,'revert','time');
    }
    if(addSpeaker)actionOrder.splice(actionOrder.indexOf('quote')+1,0,'speak');
    return {fontSize:number(value.fontSize,10,32,null),metaSize:number(value.metaSize,10,32,null),codeSize:number(value.codeSize,8,28,null),
      density:choice(value.density,['compact','standard','relaxed'],null),bubblePadding:number(value.bubblePadding,0,24,null),processGap:number(value.processGap,0,24,null),
      actionStyle:choice(value.actionStyle,['icons','text','both'],d.actionStyle),iconSize:number(value.iconSize,14,28,d.iconSize),
      userAlign:choice(value.userAlign,['start','center','end'],d.userAlign),assistantAlign:choice(value.assistantAlign,['start','center','end'],d.assistantAlign),
      actionOrder,hiddenActions:Array.isArray(value.hiddenActions)?[...new Set(value.hiddenActions)].filter(id=>actions.includes(id)):[],
      workspaceMode:choice(value.workspaceMode,['auto','pinned'],d.workspaceMode),toolOrder:order(value.toolOrder,tools),
      processHeight:value.processHeight===0?0:number(value.processHeight,20,60,d.processHeight),
      processDefault:choice(value.processDefault,['auto','open','closed','running','completed'],d.processDefault),
      runningGroupsOpen:typeof value.runningGroupsOpen==='boolean'?value.runningGroupsOpen:d.runningGroupsOpen,
      expandProcessGroups:typeof value.expandProcessGroups==='boolean'?value.expandProcessGroups:d.expandProcessGroups,
      runningDetails:choice(value.runningDetails,['closed','active','open'],d.runningDetails),
      completedDetailsOpen:typeof value.completedDetailsOpen==='boolean'?value.completedDetailsOpen:d.completedDetailsOpen,
      inputOpen:typeof value.inputOpen==='boolean'?value.inputOpen:true,outputOpen:typeof value.outputOpen==='boolean'?value.outputOpen:true,codeWrap:typeof value.codeWrap==='boolean'?value.codeWrap:true};
  }
  function layouts(value){return {narrow:normalize(value?.narrow,'narrow'),wide:normalize(value?.wide,'wide')};}
  function resolve(settings,layout){const value=normalize(settings.chatLayouts?.[layout],layout);return {...value,fontSize:value.fontSize??settings.fontSize,codeSize:value.codeSize??settings.codeSize,density:value.density??settings.density};}
  return {defaults,normalize,layouts,resolve,actions,tools};
})();
if(typeof module!=='undefined')module.exports=ChatPreferences;
