'use strict';

// Keep the original patch untouched for copying. Only unified hunks establish
// line numbers. Tool snippets can have context without any absolute position.
class ChatTurnDiff {
  constructor(text,context){
    this.parts=[];this.saved=new Map();this.size=0;
    const kind=context?.contentKind;
    if(['add','delete'].includes(kind)&&text.split('\n').every(line=>line.startsWith(kind==='add'?'+':'-'))){
      const n=text.split('\n').length;
      text=(kind==='add'?'@@ -0,0 +1,'+n+' @@\n':'@@ -1,'+n+' +0,0 @@\n')+text;
    }
    const hunks=text.split(/(?=^@@ (?:-\d+(?:,\d+)? \+\d+(?:,\d+)? )?@@)/m);
    if(!context&&hunks.length===2&&hunks[0].startsWith('diff --git ')&&
       (/^--- \/dev\/null\r?$/m.test(hunks[0])&&hunks[1].startsWith('@@ -0,0 +1')||
        /^\+\+\+ \/dev\/null\r?$/m.test(hunks[0])&&/^@@ -1(?:,\d+)? \+0,0 @@/.test(hunks[1]))){
      context={gaps:[0,0],complete:true};
    }
    if(hunks.length>1&&!hunks[0].startsWith('@@ '))hunks.shift();
    const sections=hunks.map(chunk=>this.parse(chunk));
    const gaps=context?.gaps;
    const linked=Array.isArray(gaps)&&gaps.length===sections.length+1&&gaps.length<=2048&&
      gaps.every(n=>Number.isSafeInteger(n)&&n>=0)&&gaps.reduce((a,b)=>a+b,0)<=50000&&sections.every(s=>s.valid);
    let old=0,current=0;
    this.complete=linked&&context.complete===true;
    for(const [i,section] of sections.entries()){
      const n=linked?gaps[i]:0;
      if(section.old!==old+n||section.current!==current+n)this.complete=false;
      if(n)this.gap(n,section.old-n,section.current-n);
      else if(i&&(!section.located||section.old!==old||section.current!==current))this.parts.push({divider:true});
      this.fold(section.rows);
      old=section.old+section.left;current=section.current+section.right;
    }
    const tail=linked?gaps.at(-1):0;
    if(tail)this.gap(tail,old,current);
    this.deleted=current+tail===0;
    this.length=(this.deleted?old:current)+tail;
  }
  parse(chunk){
    const lines=chunk.split('\n');if(lines.at(-1)==='')lines.pop();
    const match=lines[0]?.match(/^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/);
    const fragment=lines[0]?.trimEnd()==='@@ @@';
    if(match||fragment)lines.shift();
    const patch=match||fragment||lines.some(line=>/^[+-]/.test(line))&&lines.every(line=>!line||/^[ +\-\\]/.test(line));
    const start=i=>match?Number(match[i])-(Number(match[i+1]??1)>0?1:0):NaN;
    const old=start(1),current=start(3),rows=[];
    let left=0,right=0,valid=!!(match||fragment);
    for(const raw of lines){
      const line=raw.endsWith('\r')?raw.slice(0,-1):raw;
      if(line==='\\ No newline at end of file')continue;
      if(!match&&!fragment&&/^(diff --git |index |new file mode |deleted file mode |rename (from|to) |(?:--- |\+\+\+ )[ab]\/)/.test(line))continue;
      const prefix=patch&&/^[ +\-]/.test(line)?line[0]:'',source=prefix?line.slice(1):line;
      if(!prefix)valid=false;
      rows.push({source,prefix,type:prefix==='+'?'added':prefix==='-'?'removed':'context',
        old:prefix==='+'?null:old+(++left),current:prefix==='-'?null:current+(++right)});
    }
    if(match&&(left!==Number(match[2]??1)||right!==Number(match[4]??1)))valid=false;
    return {old,current,left,right,rows,valid,located:!!match};
  }
  gap(count,old,current,local){
    this.parts.push({count,old,current,local,offset:this.size,top:0,bottom:0});
    if(!local)this.size+=count;
  }
  fold(rows){
    // Some clients already supply more than three lines around the change.
    let start=0;
    for(let i=0;i<rows.length;){
      if(rows[i].type!=='context'){i++;continue;}
      const at=i;
      while(i<rows.length&&rows[i].type==='context')i++;
      if(at===0&&i===rows.length)break;
      const from=at+(at?3:0),to=i-(i<rows.length?3:0);
      if(to<=from)continue;
      if(from>start)this.parts.push({rows:rows.slice(start,from)});
      this.gap(to-from,rows[from].old-1,rows[from].current-1,rows.slice(from,to));
      start=to;
    }
    if(start<rows.length)this.parts.push({rows:rows.slice(start)});
  }
  lines(part,start,end){
    if(part.local)return part.local.slice(start,end);
    const rows=[];
    for(let i=start;i<end;i++)rows.push({type:'context',prefix:' ',old:part.old+i+1,current:part.current+i+1,source:this.saved.get(part.offset+i)});
    return rows;
  }
  async load(part,start,end,read){
    if(part.local)return;
    const until=part.offset+end;
    // Fixed page boundaries let a phone replay the very same pages offline
    // whether a gap was opened from above, below or in the complete file.
    for(let page=Math.floor((part.offset+start)/20)*20;page<until;page+=20){
      const stop=Math.min(page+20,until);
      for(let cursor=page;cursor<stop;){
        if(this.saved.has(cursor)){cursor++;continue;}
        const result=await read(cursor);
        const rows=result?.text?.endsWith('\n')?result.text.slice(0,-1).split('\n'):[];
        const next=cursor+rows.length;
        if(!result?.available||result.fileContext!==1||result.offset!==cursor||!rows.length||next>Math.min(page+20,this.size)||
           result.next!==(next===this.size?null:next))throw Error('这段上下文已不可用');
        for(const source of rows)this.saved.set(cursor++,source);
      }
    }
  }
  async file(start,end,read){
    const output=[];
    for(const part of this.parts){
      if(part.rows){
        for(const row of part.rows){
          const number=this.deleted?row.old:row.current;
          if(number>start&&number<=end)output.push({type:'context',prefix:'',current:number,source:row.source});
        }
      }else if(part.count){
        const base=this.deleted?part.old:part.current,from=Math.max(0,start-base),to=Math.min(part.count,end-base);
        if(from>=to)continue;
        await this.load(part,from,to,read);
        for(const row of this.lines(part,from,to))output.push({type:'context',prefix:'',current:this.deleted?row.old:row.current,source:row.source});
      }
    }
    return output;
  }
}
