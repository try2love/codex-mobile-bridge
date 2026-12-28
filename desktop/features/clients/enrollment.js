'use strict';

// Desktop-only enrollment controls, mounted on the existing account and switch transactions.
const ClientEnrollment=(()=>{
  Object.assign(BridgeI18n.dictionary,{
    '用此电脑的浏览器授权 DeepSeek。登录完成后，当前接入保持不变。':'Authorize DeepSeek in your browser. Your current account stays active.',
    '在独立窗口登录 Claude，建议使用邮箱验证码。登录完成后，只退出新窗口所属的 Claude 实例。':'Sign in to the new Claude window, preferably with an email code. When done, quit only that instance.',
    '在浏览器中登录个人 Google 账号。此方式使用本机 Antigravity CLI，现有登录保持不变。':'Sign in to a personal Google account in your browser using the installed Antigravity CLI. Your current sign-in stays active.',
    '在浏览器中授权，保存后可单独切换桌面账号或选择官方远控账号。':'Authorize in your browser, then choose the desktop and Official Remote accounts separately.',
    '登录后只退出新开的 Claude 实例，网关将自动保存。':'After signing in, quit only the new Claude instance to save it automatically.',
    '在浏览器中完成授权，返回后可继续使用当前账号。':'Finish authorization in your browser. Your current account will stay active.',
    '已保存官方账号，当前登录保持不变。':'Account saved. Your current sign-in is unchanged.',
    '切换到桌面端':'Use on desktop',
    '桌面端已切换':'Desktop account switched',
    '重新授权后可用于桌面端':'Sign in again to use this account on desktop',
    '请重新授权此账号以用于桌面端':'Sign in again to use this account on desktop.',
    '请先启动网关，再切换 ZCode 桌面账号':'Start the gateway before switching the ZCode desktop account.',
    '请先正常退出 ZCode，再切换桌面账号':'Quit ZCode normally, then switch the desktop account.',
    '无法核验 ZCode 的本机连接，请检查安装后重试':'Check the ZCode installation and try the local connection again.',
    'ZCode 有任务运行或任务状态尚未确认，请稍后重试':'ZCode tasks are running or their status is unknown. Try again later.',
    'ZCode 登录状态有变化，请刷新后重试':'ZCode sign-in changed. Refresh and try again.',
    '此 ZCode 暂不支持桌面登录切换':'This ZCode installation does not support desktop account switching.',
    '切换未完成，已恢复原桌面登录':'Switch failed. The previous desktop sign-in was restored.',
    '未能核验桌面登录，请在 ZCode 中检查当前账号':'Could not verify the desktop sign-in. Check the active account in ZCode.',
    '已选择远控账号，可在连接设置中连接。':'Remote account selected. Connect in Connection settings.',
    '用于官方远控':'Use for Official Remote','官方远控已选用':'Selected for Official Remote',
    '更新授权':'Update authorization',
    '使用新授权连接官方远控？网关将先验证本机设备。':'Use the new authorization for Official Remote? The gateway will verify this device first.',
    '从网关移除此账号？桌面端将保持登录。':'Remove this account from the gateway? ZCode will stay signed in on desktop.',
    '切换官方远控使用的账号？网关将先验证本机设备。':'Change the account for Official Remote? The gateway will verify this device first.',
    '重新打开登录页':'Reopen sign-in page','检查登录状态':'Check sign-in status','移除账号':'Remove account',
    '未能打开独立登录窗口，请重试':'Could not open a separate sign-in window. Try again.',
    '请正常退出独立登录窗口后重试':'Quit the separate sign-in window and try again.',
    '此系统暂不支持独立 Claude 登录窗口':'Separate Claude sign-in windows are unavailable on this system.',
    '此系统暂不支持隔离 Google 登录':'Isolated Google sign-in is unavailable on this system.',
    '未找到支持独立登录的 Antigravity CLI':'An Antigravity CLI with isolated sign-in was not found.',
    '未收到独立 Google 登录，请重试':'No new Google sign-in was received. Try again.',
    '账号操作正在进行，请稍后重试':'Another account operation is in progress. Try again shortly.',
    '登录未完成，请重新添加':'Sign-in did not finish. Add the account again.',
    '无法打开登录页，请重试':'Unable to open the sign-in page. Try again.',
    '官方远控配置已变化，请刷新后重试':'Official Remote settings changed. Refresh and try again.',
    '请先在连接设置中保存本机官方远控链接':'Save the Official Remote link for this computer in Connection settings first.',
    '请先断开官方远控并关闭登录窗口':'Disconnect Official Remote and close the sign-in window first.',
    '此账号下未找到链接对应的本机设备':'The device in this link was not found in this account.',
    '官方远控账号操作失败，请重试':'The remote account operation failed. Try again.',
    'ZCode 登录目录或密钥已变化，请重新保存账号':'The ZCode profile or its key changed. Save the account again.',
    'ZCode 登录目录已变化，请重新保存账号':'The ZCode profile changed. Save the account again.',
    '添加方式':'Add using','API 配置':'API setup','从本机导入':'Local import','本机配置':'Local profile','导入配置':'Import JSON',
    '快速填写':'Presets','使用 DeepSeek 官方 API · api.deepseek.com':'DeepSeek API · api.deepseek.com',
    '选择配置':'Choose configuration','填入 API 配置':'Fill API settings','当前接入已变化，请重新选择配置':'The active profile changed. Select the configuration again.',
    '已填入密钥':'Key supplied','需填写密钥':'Key required','配置文件最大为 256 KB':'The file must be 256 KB or smaller.',
    '无法解析 JSON，请检查配置内容':'Check the JSON syntax and try again.',
    '请在官方账号页登录，或从已登录的客户端导入':'Sign in with an official account or import an existing local sign-in.',
    '请检查 API 地址，只有本机服务可使用 HTTP':'Check the API URL. Only local services can use HTTP.',
    '配置的协议或认证方式与当前客户端不匹配':'This protocol or authentication method is incompatible with this client.',
    '未识别到有效的 API 配置，请检查地址、模型和密钥':'Check the API URL, models and key, then try again.',
    '文件读取失败，请重新选择':'Cannot read this file. Choose it again.',
    '选择 JSON 文件':'Choose JSON file','预览配置':'Preview','清空':'Clear','粘贴 JSON':'Paste JSON',
    '批量添加':'Add multiple','单条预览':'Single preview','保存所选':'Save selected','接入已保存':'Saved',
    '需填写模型':'Model required','请先刷新账号列表核对':'Refresh the account list to verify this entry.',
    '全选可添加项':'Select all ready','取消全选':'Deselect all','正在处理…':'Working…',
    '保存已停止，后续配置尚未提交。':'Saving stopped. Remaining entries have not been submitted.',
    '请勾选要保存的配置。缺少信息的条目可在单条预览中补全。':'Select configurations to save. Complete missing details in the single preview.',
    '支持 Codex API 账号、通用 API 配置和 OPENAI_API_KEY。':'Use a Codex API account, API settings or OPENAI_API_KEY.',
    '支持 Claude API 账号、Claude Code 的 settings.json 和桌面网关配置。':'Use a Claude API account, Claude Code settings.json or a desktop gateway configuration.',
    '跳过的配置':'Skipped entries','请选择包含 ChatGPT 登录的 Codex auth.json 文件':'Choose a Codex auth.json file containing a ChatGPT sign-in.',
    '本机 Ollama':'Local Ollama','为本机 Ollama 自动填入占位密钥。':'A placeholder key is used for local Ollama.',
    '支持 DEEPSEEK_API_KEY 或 DeepSeek 官方 API 配置。':'Use DEEPSEEK_API_KEY or official DeepSeek API settings.',
    '支持 ZCode 个人服务商配置，或带 apiFormat 的 API 配置。':'Use a ZCode personal provider or API settings with apiFormat.',
    '导入桌面 API':'Import desktop API','读取桌面配置':'Read desktop settings',
    '请先在 Claude Desktop 中启用已保存的 API 配置':'Activate a saved API profile in Claude Desktop first.',
    '无法读取 Claude Desktop 的接入配置':'Could not read Claude Desktop settings.',
    '先在 Claude Code 中登录，再保存当前配置目录。':'Sign in to Claude Code, then save its profile directory.',
    'Claude 配置目录':'Claude profile directory','从 Claude Desktop 导入 API':'Import API settings from Claude Desktop',
    '授权方式':'Sign-in method','浏览器登录':'Browser','设备码登录':'Device code',
    '设备码已复制':'Device code copied','登录链接已复制':'Sign-in link copied','复制设备码':'Copy code','复制登录链接':'Copy sign-in link',
    '在官方登录页输入下方设备码。':'Enter the code below on the official sign-in page.',
    '设备码登录未完成，请重试或改用浏览器登录。':'Device sign-in did not finish. Retry or use your browser.',
    '在另一台设备上打开官方登录页并输入设备码。':'Open the official sign-in page on another device and enter the code.',
    '在这台电脑的浏览器中完成 ChatGPT 授权。':'Authorize ChatGPT in a browser on this computer.',
    '获取设备码':'Get device code','开始登录':'Start sign-in','编辑接入':'Edit access',
    '在 Claude Desktop 登录后保存当前接入。若使用网关模式，将保存当前 API。':'Sign in to Claude Desktop and save its current profile. Gateway mode saves the active API settings.',
    '先在 Antigravity 登录 Google 账号，再正常退出 App、CLI 和 IDE。':'Sign in to Google in Antigravity, then quit the app, CLI and IDE.',
    '先在 ZCode 登录，回到这里保存官方账号。':'Sign in to ZCode, then return here to save the account.',
    '先在 DeepSeek 中登录，回到这里保存账号。':'Sign in to DeepSeek, then return here to save the account.',
    '修改 API 地址、协议或认证方式后，请重新填写 API Key':'Re-enter the API key after changing the URL, protocol or authentication method.',
    '登录已过期，请重新登录':'This sign-in expired. Start again.',
    '登录方式未通过验证':'Unsupported sign-in method.',
    '企业 SSO':'Enterprise SSO','Claude 订阅':'Claude subscription','Console 账号':'Console account',
    '在浏览器中完成企业单点登录。新账号会保存在独立配置目录。':'Finish single sign-on in the browser. Your new sign-in will use its own profile.',
    'Console 账号按 API 用量计费。请在浏览器中完成授权。':'Console accounts use API billing. Authorize in the browser.',
    '服务地址或认证方式已更改，请重新填写 API Key。':'The endpoint or authentication method changed. Re-enter your API key.',
    '所选登录文件已变化，请重新选择':'This sign-in file changed. Choose the file again.',
    '请通过文件选择器导入登录':'Choose a sign-in file to import.',
    '选择 auth.json':'Choose auth.json','登录新账号':'Sign in to a new account',
    '在浏览器中完成 Claude 授权。新账号会保存在独立配置目录。':'Authorize Claude in the browser. The new sign-in will use its own profile.',
    '正在核验登录…':'Verifying sign-in…','正在取消登录…':'Cancelling sign-in…',
    '登录未完成。可在终端运行 claude auth login，再从本机导入。':'Sign-in incomplete. Run claude auth login in Terminal, then import the local profile.',
    '无法获取登录状态，请刷新后重试':'Could not check sign-in status. Refresh and try again.',
    '账号已保存，可在列表中切换。':'Account saved. Select it in the list to switch.',
    '未找到 Claude Code CLI':'Claude Code CLI was not found.',
    '请先完成或取消正在进行的登录':'Complete or cancel the current sign-in first.',
    '打开客户端':'Open app','已登录，刷新':'Refresh after sign-in',
    '已请求启动，请在原客户端登录。':'Launch requested. Sign in using the app.',
    '客户端已在运行，请在原客户端登录。':'The app is running. Sign in there.',
    '当前接入请在原客户端登录':'Sign in using the original app.',
    '无法核对客户端状态，请在原客户端登录':'Could not verify the app status. Sign in using the original app.',
    '未找到已配置的桌面应用，请重新扫描':'Configured desktop app not found. Scan again.',
  });
  const t=BridgeI18n.t;
  const text=(el,key)=>{
    if(el.dataset.i18n!==key)el.dataset.i18n=key;
    if(el.textContent!==t(key))el.textContent=t(key);
    return el;
  };
  function node(tag,key,cls){
    const el=document.createElement(tag);
    if(cls)el.className=cls;
    if(key)text(el,key);
    return el;
  }
  function button(key,fn,cls){
    const el=node('button',key,cls);
    el.type='button';el.onclick=fn;return el;
  }
  function label(key,input){
    const el=node('label');el.append(node('span',key),input);return el;
  }
  function group(key){
    const el=node('div',null,'enroll-options');
    el.setAttribute('role','group');el.setAttribute('aria-label',t(key));el.dataset.i18nAriaLabel=key;
    el.onkeydown=event=>{
      const buttons=[...el.children].filter(n=>!n.disabled&&!n.hidden);
      const i=buttons.indexOf(event.target),n=buttons.length;
      const next={ArrowLeft:(i+n-1)%n,ArrowRight:(i+1)%n,Home:0,End:n-1}[event.key];
      if(i<0||next===undefined||event.altKey||event.ctrlKey||event.metaKey)return;
      event.preventDefault();buttons[next].click();buttons[next].focus();
    };
    return el;
  }
  function visible(el,show){el?.classList.toggle('enroll-hidden',!show);}
  function disable(el,disabled){if(el.disabled!==!!disabled)el.disabled=!!disabled;}
  function hideKey(input){
    if(input?.type==='text')input.parentElement.querySelector('.secret-eye')?.click();
  }
  function directory(input,owner){
    const choose=button('选择文件夹',async()=>{
      const generation=owner.generation;
      const path=await window.bridgeDesktop.choose('folder').catch(()=>null);
      if(path&&generation===owner.generation&&input.isConnected&&input.closest('details')?.open){
        input.value=path;input.dispatchEvent(new Event('input',{bubbles:true}));
      }
    });
    const row=node('div',null,'enroll-path');input.before(row);row.append(input,choose);
  }
  function apiFields(panel){
    if(panel.editName)return {name:panel.editName.input,baseUrl:panel.editUrl.input,model:panel.editModels.input,
      key:panel.editKey.input,scheme:panel.editAuth,format:panel.editApiFormat};
    return {name:panel.name.input,baseUrl:(panel.url||panel.baseUrl).input,model:panel.model.input,key:panel.key.input,scheme:panel.scheme};
  }
  // Bind an unsaved key to the destination it was entered for, including a JSON or WSL draft.
  function bindDraftKey(fields){
    const {baseUrl,format,scheme,key}=fields;
    const notice=node('p','服务地址或认证方式已更改，请重新填写 API Key。','account-muted');
    notice.setAttribute('role','status');notice.hidden=true;
    key.closest('label').after(notice);
    const target=()=>JSON.stringify([baseUrl.value.trim().replace(/\/+$/,''),format?.value,scheme?.value]);
    let bound;
    function remember(){bound=key.value&&baseUrl.value.trim()?target():null;notice.hidden=true;}
    function check(){
      if(!key.value||bound===target())return;
      if(!bound){if(baseUrl.value.trim())remember();return;}
      hideKey(key);key.value='';bound=null;notice.hidden=false;
    }
    baseUrl.addEventListener('input',()=>{if(bound)check();});
    baseUrl.addEventListener('change',check);
    for(const input of [format,scheme])input?.addEventListener('change',check);
    key.addEventListener('input',remember);
    remember();return remember;
  }
  function fill(fields,row,model){
    hideKey(fields.key);
    fields.name.value=row.name;
    fields.baseUrl.value=row.baseUrl;
    if(fields.scheme)fields.scheme.value=row.authScheme;
    if(fields.format)fields.format.value=row.apiFormat;
    fields.key.value=row.apiKey;
    fields.key.dispatchEvent(new Event('input',{bubbles:true}));
    fields.baseUrl.dispatchEvent(new Event('input',{bubbles:true}));
    fields.model.value=model;
    fields.model.dispatchEvent(new Event('input',{bubbles:true}));
    (row.apiKey?fields.name:fields.key).focus({preventScroll:true});
  }
  function presets(provider,fields,{wsl=false}={}){
    if(provider==='deepseek')return node('p','使用 DeepSeek 官方 API · api.deepseek.com','account-muted');
    const wrap=node('div',null,'enroll-presets');
    wrap.append(node('span','快速填写'));
    const entries={
      openai:['OpenAI Responses','https://api.openai.com/v1','openai-responses','bearer'],
      router:['OpenRouter','https://openrouter.ai/api/v1','openai-responses','bearer'],
      ollama:['本机 Ollama','http://localhost:11434/v1','openai-responses','bearer'],
      anthropic:['Anthropic Messages','https://api.anthropic.com','anthropic-messages','x-api-key'],
      deepseek:['DeepSeek','https://api.deepseek.com','openai-chat-completions','bearer'],
      deepseekClaude:['DeepSeek','https://api.deepseek.com/anthropic','anthropic-messages','bearer']
    };
    const available={codex:['openai','router','ollama'],claude:['anthropic','deepseekClaude'],
      zcode:['openai','anthropic','deepseek','router','ollama']};
    const local=node('span','为本机 Ollama 自动填入占位密钥。');
    const localUrl=entries.ollama[1];
    const update=()=>{
      if(fields.key.value==='ollama'&&fields.baseUrl.value!==localUrl&&wrap.dataset.local)fields.key.value='';
      if(fields.key.value!=='ollama')delete wrap.dataset.local;
      local.hidden=!wrap.dataset.local;
    };
    fields.baseUrl.addEventListener('input',update);
    fields.key.addEventListener('input',update);
    for(const id of available[provider]||[]){
      if(wsl&&id==='ollama')continue;
      const [name,url,format,scheme]=entries[id];
      const btn=button(name,()=>{
        if(fields.baseUrl.value.replace(/\/+$/,'')!==url||provider==='claude'&&fields.scheme.value!==scheme||
            fields.format?.options.length&&fields.format.value!==format){
          fields.key.value='';fields.model.value='';hideKey(fields.key);
        }
        fields.baseUrl.value=url;
        if(fields.scheme)fields.scheme.value=scheme;
        if(fields.format)fields.format.value=format;
        if(!fields.name.value||fields.name.value===wrap.dataset.filledName)fields.name.value=t(name);
        wrap.dataset.filledName=t(name);
        if(id==='ollama'&&!fields.key.value){fields.key.value='ollama';wrap.dataset.local='1';}
        fields.key.dispatchEvent(new Event('input',{bubbles:true}));
        fields.baseUrl.dispatchEvent(new Event('input',{bubbles:true}));fields.key.focus();
      });
      btn.dataset.preset=id;btn.title=url;
      wrap.append(btn);
    }
    wrap.append(local);update();
    return wrap;
  }

  // File and pasted drafts live only for this editor. Previewing does not fetch models or save.
  function importer(provider,{multiple,apply,save,cli=false}){
    const box=node('div',null,'enroll-import');
    const source=node('textarea');source.rows=3;source.spellcheck=false;source.autocomplete='off';
    source.maxLength=ClientApiImport.maxBytes;
    const sample=provider==='deepseek'?{DEEPSEEK_API_KEY:'…'}:
      {name:'Work',baseUrl:'https://api.example.com/v1',apiKey:'…',...(provider==='zcode'?{apiFormat:'openai-responses'}:{}),model:'model-id'};
    source.placeholder=JSON.stringify(sample);
    const file=node('input');file.type='file';file.accept='.json,application/json';file.hidden=true;
    const preview=node('div',null,'enroll-preview'),feedback=node('p',null,'error');
    feedback.setAttribute('role','alert');
    const select=node('select'),model=node('select'),selection=label('选择配置',select),modelField=label('默认模型',model);
    const skipped=node('p',null,'account-muted'),count=node('strong');
    skipped.append(node('span','跳过的配置'),' · ',count);
    const details=node('dl'),use=button('填入 API 配置',()=>{
      const row=rows[select.selectedIndex];
      if(!row||row.submitted||!box.isConnected||running)return;
      const selected=multiple?row.models.join('\n'):model.value;
      if(apply(row,selected)!==false)clear();
      else text(feedback,'当前接入已变化，请重新选择配置');
    },'primary');
    const single=node('div'),batch=node('div',null,'enroll-batch');
    const change=button('批量添加',()=>mode(!single.hidden));
    single.append(selection,details,modelField,use);
    preview.append(skipped,change,single,batch);preview.hidden=true;
    let revision=0,rows=[],running=false,sync=()=>{};
    function mode(multi){
      single.hidden=multi;batch.hidden=!multi;
      text(change,multi?'单条预览':'批量添加');
    }
    function clear(keepSource=false){
      revision++;rows=[];preview.hidden=true;running=false;sync=()=>{};
      batch.replaceChildren();mode(false);
      select.replaceChildren();model.replaceChildren();details.replaceChildren();
      if(!keepSource)source.value='';
      file.value='';feedback.textContent='';delete feedback.dataset.i18n;
    }
    function show(){
      const row=rows[select.selectedIndex];if(!row||row.submitted)return;
      details.replaceChildren();
      for(const [key,value] of [
        ['名称',row.name],['API 地址',row.baseUrl],['API 协议',row.apiFormat],
        ...(provider==='claude'?[['认证方式',row.authScheme]]:[]),
        ['API Key',row.apiKey?'已填入密钥':'需填写密钥'],
        ...(row.models.length&&provider!=='deepseek'?[['模型 ID',row.models.join(' · ')]]:[])
      ]){
        const item=node('dd');if(key==='API Key')text(item,value);else item.textContent=value;
        details.append(node('dt',key),item);
      }
      model.replaceChildren(...row.models.map(name=>new Option(name,name)));
      modelField.hidden=multiple||row.models.length<2;
      selection.hidden=rows.length<2;preview.hidden=false;
    }
    function prepareBatch(){
      change.hidden=!save||rows.length<2;
      if(change.hidden)return;
      const list=node('div'),total=node('span'),controls=node('div',null,'account-actions');
      list.setAttribute('aria-live','polite');
      const items=rows.map((row,index)=>{
        const check=node('input'),line=node('label'),description=node('span'),state=node('span');
        check.type='checkbox';check.onchange=()=>sync();
        const title=node('strong'),meta=node('span',null,'account-muted');
        const models=provider==='deepseek'?[]:multiple?row.models:row.models.slice(0,1);
        title.textContent=row.name;
        meta.textContent=[row.baseUrl,row.apiFormat,provider==='claude'?row.authScheme:'',...models].filter(Boolean).join(' · ');
        description.append(title,meta);line.append(check,description,state);list.append(line);
        const item={index,row,check,state,complete:!!ClientApiImport.creation(row,provider,cli)};
        if(!item.complete)text(state,row.apiKey?'需填写模型':'需填写密钥');
        if(provider==='codex'&&row.apiKey&&!row.models.length){
          const field=item.model=node('input');
          field.autocomplete='off';field.spellcheck=false;field.maxLength=200;
          field.placeholder=t('默认模型');field.dataset.i18nPlaceholder='默认模型';
          field.setAttribute('aria-label',t('默认模型')+' · '+row.name);
          field.oninput=()=>{
            if(running||row.submitted)return;
            row.models=field.value.trim()?[field.value.trim()]:[];
            item.complete=!!ClientApiImport.creation(row,provider);
            state.hidden=item.complete;
            if(!item.complete)check.checked=false;
            if(select.selectedIndex===index)show();
            sync();
          };
          list.append(field);
        }
        return item;
      });
      const selected=()=>items.filter(item=>item.check.checked&&item.complete&&!item.row.submitted);
      const ready=()=>items.filter(item=>item.complete&&!item.row.submitted);
      const all=button('全选可添加项',()=>{
        const enable=selected().length!==ready().length;
        for(const item of ready())item.check.checked=enable;
        sync();
      });
      const submit=button('保存所选',async()=>{
        if(running||batch.hidden||!box.isConnected||!selected().length)return;
        const current=revision;
        running=true;feedback.textContent='';delete feedback.dataset.i18n;sync();
        for(const {row,check,state,index} of selected()){
          if(current!==revision||!box.isConnected||!box.getClientRects().length)break;
          state.hidden=false;text(state,'正在保存…');
          const ok=await save(ClientApiImport.creation(row,provider,cli));
          if(current!==revision)return;
          row.submitted=true;row.apiKey='';check.checked=false;
          select.options[index].disabled=true;
          text(state,ok?'接入已保存':'请先刷新账号列表核对');
          if(!ok){
            state.classList.add('error');
            text(feedback,'保存已停止，后续配置尚未提交。');
            break;
          }
        }
        if(current!==revision)return;
        running=false;
        const remaining=rows.findIndex(row=>!row.submitted);
        change.hidden=remaining<0;
        if(remaining>=0){select.selectedIndex=remaining;show();}
        sync();
      },'primary');
      sync=()=>{
        for(const item of items){
          disable(item.check,running||!item.complete||item.row.submitted);
          if(item.model)disable(item.model,running||item.row.submitted);
        }
        const available=ready().length;
        disable(all,running||!available);
        text(all,available&&selected().length===available?'取消全选':'全选可添加项');
        const amount=String(selected().length);
        if(total.textContent!==amount)total.textContent=amount;
        disable(submit,running||amount==='0');disable(change,running);
      };
      controls.append(submit,all,node('span','已选择'),total);
      batch.append(node('p','请勾选要保存的配置。缺少信息的条目可在单条预览中补全。','account-muted'),list,controls);
      sync();
    }
    const errors={size:'配置文件最大为 256 KB',json:'无法解析 JSON，请检查配置内容',login:'请在官方账号页登录，或从已登录的客户端导入',
      url:'请检查 API 地址，只有本机服务可使用 HTTP',format:'配置的协议或认证方式与当前客户端不匹配'};
    function read(raw){
      clear();
      try{
        const result=ClientApiImport.preview(raw,provider);
        rows=result.rows;skipped.hidden=!result.skipped;count.textContent=String(result.skipped);
      }
      catch(error){text(feedback,errors[error.message]||'未识别到有效的 API 配置，请检查地址、模型和密钥');return;}
      for(const row of rows)select.add(new Option(row.name+' · '+row.baseUrl));
      show();prepareBatch();
    }
    source.oninput=()=>clear(true);
    select.onchange=show;
    file.onchange=async()=>{
      const item=file.files?.[0];if(!item)return;
      clear();const current=revision;
      if(item.size>ClientApiImport.maxBytes){text(feedback,errors.size);return;}
      try{
        const raw=await item.text();
        if(revision===current&&box.isConnected)read(raw);
      }catch{if(revision===current)text(feedback,'文件读取失败，请重新选择');}
    };
    const actions=node('div',null,'account-actions');
    actions.append(button('选择 JSON 文件',()=>file.click()),button('预览配置',()=>read(source.value)),button('清空',()=>clear()));
    const instructions={codex:'支持 Codex API 账号、通用 API 配置和 OPENAI_API_KEY。',
      claude:'支持 Claude API 账号、Claude Code 的 settings.json 和桌面网关配置。',
      deepseek:'支持 DEEPSEEK_API_KEY 或 DeepSeek 官方 API 配置。',zcode:'支持 ZCode 个人服务商配置，或带 apiFormat 的 API 配置。'};
    box.append(node('p',instructions[provider],'account-muted'),label('粘贴 JSON',source),file,actions,feedback,preview);
    return {box,clear,sync:()=>sync(),busy:()=>running};
  }

  function setupCli(panel){
    const actions=panel.form.querySelector('.cli-access-form-actions');
    panel.form.replaceChildren();
    ApiAccessEditor.mount(panel,{connectionFields:[panel.name.label,panel.baseUrl.label,panel.schemeRow,panel.key.label],actions});
    panel.draftModelContext=()=>JSON.stringify([panel.editId,panel.baseUrl.input.value,panel.key.input.value,panel.scheme.value]);
    panel.draftModelRequest=()=>({provider:'claude',action:'modelsDraft',baseUrl:panel.baseUrl.input.value,apiKey:panel.key.input.value,
      authScheme:panel.scheme.value,...(panel.editId?{id:panel.editId}:{})});
    panel.baseUrl.input.oninput=panel.key.input.oninput=panel.scheme.onchange=()=>panel.clearDraftModels();
    const native=node('div',null,'enroll-native');
    const name=node('input'),path=node('input');
    name.maxLength=80;path.autocomplete='off';name.autocomplete='off';
    const info=node('p',null,'account-muted');info.setAttribute('role','status');
    panel.native.onclick=()=>panel.perform({provider:'claude',action:'importCurrent',name:name.value.trim()||t('本机原生接入'),
      ...(path.value.trim()?{directory:path.value.trim()}:{})});
    const save=button('导入桌面 API',()=>{
      if(desktopId)panel.perform({provider:'claude',action:'importDesktop',desktopId});
    },'primary');
    let desktopId='',revision=0;
    const read=button('读取桌面配置',async()=>{
      if(panel.busy)return;
      const current=++revision;
      desktopId='';save.hidden=true;read.disabled=true;text(info,'正在读取…');
      try{
        const value=await clientApi.desktopSessions({action:'accounts',provider:'claude',operation:'list'});
        if(current!==revision||!native.isConnected)return;
        if(value.current?.kind!=='api'||!value.activeId||value.activeId==='current'||
           !value.accounts?.some(row=>row.id===value.activeId&&row.kind==='api'&&row.saved!==false)){
          text(info,'请先在 Claude Desktop 中启用已保存的 API 配置');return;
        }
        desktopId=value.activeId;
        delete info.dataset.i18n;info.textContent=value.accounts.find(row=>row.id===desktopId).name;
        save.hidden=false;
      }catch{if(current===revision)text(info,'无法读取 Claude Desktop 的接入配置');}
      finally{if(current===revision)read.disabled=false;}
    });
    save.hidden=true;
    const buttons=node('div',null,'account-actions');buttons.append(read,save);
    native.append(node('p','先在 Claude Code 中登录，再保存当前配置目录。','account-muted'),
      label('接入名称（可选）',name),label('Claude 配置目录',path),panel.native,
      node('h4','从 Claude Desktop 导入 API'),buttons,info);
    directory(path,panel);
    return {box:native,update:()=>{path.placeholder=panel.value?.claude?.nativeDirectory||'~/.claude';},
      clear:()=>{revision++;desktopId='';name.value=path.value=info.textContent='';delete info.dataset.i18n;save.hidden=true;read.disabled=false;}};
  }

  function setupClaudeLogin(panel){
    const box=node('div',null,'enroll-native enroll-claude-login');
    const name=node('input'),status=node('p',null,'account-muted'),actions=node('div',null,'account-actions');
    name.maxLength=80;name.autocomplete='off';name.placeholder='Claude Code';
    status.setAttribute('role','status');
    let login={},seen,timer,revision=0,busy=false,cancelling=false,failure='';
    const pending=()=>['starting','waiting','checking'].includes(login.phase);
    const methods=group('授权方式');
    let method='browser';
    for(const [id,label] of [['browser','Claude 订阅'],['sso','企业 SSO'],['console','Console 账号']]){
      const option=button(label,()=>{method=id;failure='';login={};render();});
      option.dataset.method=id;methods.append(option);
    }
    const start=button('登录新账号',()=>request('login',{name:name.value.trim()||'Claude Code',loginMethod:method}),'primary');
    const cancel=button('取消登录',()=>request('cancelLogin',{id:login.id}));
    actions.append(start,cancel);
    box.append(methods,label('接入名称（可选）',name),status,actions);
    function clearTimer(){clearTimeout(timer);timer=null;}
    async function request(action,params={}){
      if(busy||panel.busy||!box.isConnected||!panel.editorDetails.open)return;
      clearTimer();
      const current=++revision;
      busy=true;failure='';render();
      try{
        const result=await panel.request({provider:'claude',action,...params});
        if(current!==revision)return;
        login=result||{};
        if(action==='cancelLogin')cancelling=true;
        if(action==='login')cancelling=false;
        if(login.phase==='complete'){
          name.value='';
          await panel.refresh();
        }
      }catch(error){
        if(current===revision)failure=action==='loginStatus'?'无法获取登录状态，请刷新后重试':error.message;
      }finally{
        if(current===revision){busy=false;render();}
      }
    }
    function render(){
      const waiting=pending();
      const disabled=busy||panel.busy;
      for(const btn of methods.children){
        disable(btn,disabled||waiting);
        btn.setAttribute('aria-pressed',String(btn.dataset.method===method));
      }
      disable(name,disabled||waiting);disable(start,disabled||waiting);
      visible(start,!waiting);visible(cancel,waiting);
      disable(cancel,disabled||cancelling);
      const messages={
        starting:'正在准备登录',waiting:'请在此电脑的浏览器完成官方登录',checking:'正在核验登录…',
        complete:'账号已保存，可在列表中切换。',failed:'登录未完成。可在终端运行 claude auth login，再从本机导入。',
        cancelled:'登录已取消'
      };
      const hint=method==='sso'?'在浏览器中完成企业单点登录。新账号会保存在独立配置目录。'
        :method==='console'?'Console 账号按 API 用量计费。请在浏览器中完成授权。':'在浏览器中完成 Claude 授权。新账号会保存在独立配置目录。';
      text(status,failure||(waiting&&cancelling?'正在取消登录…':messages[login.phase])||hint);
      if(!waiting||failure||!box.getClientRects().length){clearTimer();return;}
      if(!timer&&!disabled)timer=setTimeout(()=>{timer=null;request('loginStatus');},1800);
    }
    return {box,sync:active=>{
      if(!busy&&panel.value!==seen){
        seen=panel.value;
        const state=seen?.claudeLogin;
        if(state?.id){
          if(state.id!==login.id)cancelling=false;
          if(state.id!==login.id||pending())login=state;
          if(pending()){name.value=login.name||'';method=login.loginMethod||'browser';}
          failure='';
        }
      }
      visible(box,active==='official');
      render();
    },clear:(reset=false)=>{
      ++revision;clearTimer();name.value='';busy=false;failure='';
      if(reset||!pending()){login={};method='browser';cancelling=false;}
      else name.value=login.name||'';
      if(reset)seen=null;
    }};
  }

  function setupDesktopLogin(panel,editor){
    const provider=panel.provider,relay=provider==='zcode';
    const hints={
      claude:'在独立窗口登录 Claude，建议使用邮箱验证码。登录完成后，只退出新窗口所属的 Claude 实例。',
      deepseek:'用此电脑的浏览器授权 DeepSeek。登录完成后，当前接入保持不变。',
      antigravity:'在浏览器中登录个人 Google 账号。此方式使用本机 Antigravity CLI，现有登录保持不变。',
      zcode:'在浏览器中授权，保存后可单独切换桌面账号或选择官方远控账号。'
    };
    const box=node('div',null,'enroll-native enroll-official');
    const name=node('input'),status=node('p',null,'account-muted'),actions=node('div',null,'account-actions');
    name.maxLength=80;name.autocomplete='off';
    status.setAttribute('role','status');
    let login={},revision=0,timer,loaded=false,busy=false,opened='',failure='',message='',method='zai';
    const pendingPhase=phase=>['starting','waiting','checking'].includes(phase);
    const pending=()=>pendingPhase(login.phase);
    const active=()=>!panel.disposed&&editor.open&&box.isConnected&&!box.classList.contains('enroll-hidden');
    const methods=group('授权方式'),accounts=node('div',null,'enroll-remotes');
    if(relay){
      for(const [id,title] of [['zai','Z.AI'],['bigmodel','BigModel']]){
        const btn=button(title,()=>{method=id;failure='';message='';render();});
        btn.dataset.method=id;methods.append(btn);
      }
      box.append(methods);
    }
    const start=button('登录新账号',()=>request('login-start',{
      name:name.value.trim(),language:BridgeI18n.language()==='en'?'en':'zh',...(relay?{loginMethod:method}:{})
    }),'primary');
    const open=button('重新打开登录页',()=>request('login-open',{id:login.id}));
    const cancel=button('取消登录',()=>request('login-cancel',{id:login.id}));
    const refresh=button('检查登录状态',()=>request('login-status'));
    actions.append(start,open,cancel,refresh);
    box.append(node('p',hints[provider],'account-muted'),label('接入名称（可选）',name),actions,status);
    const remoteStatus=node('p',null,'account-muted');
    if(relay){
      remoteStatus.setAttribute('role','status');
      accounts.hidden=true;
      panel.rows.after(accounts);
    }
    editor.append(box);
    let remoteRead=null;
    function loadRemotes(){
      if(!relay||panel.disposed||!panel.value||!panel.root.getClientRects().length||
          panel.root.closest('.client-pane-hidden')||editor.open||remoteRead===panel.value)return;
      const expected=remoteRead=panel.value,current=revision;
      panel.request({action:'login-status'}).then(result=>{
        if(!panel.disposed&&expected===remoteRead&&current===revision&&!editor.open)remoteRows(result?.accounts);
      }).catch(()=>{
        if(current===revision&&expected===remoteRead&&!panel.disposed)remoteRows([],true);
      });
    }

    function remoteRows(rows,failed=false){
      const hide=!rows?.length&&!failed;
      if(accounts.hidden!==hide)accounts.hidden=hide;
      accounts.replaceChildren();
      if(hide)return;
      if(failed){accounts.append(node('p','官方远控账号操作失败，请重试','account-muted'));return;}
      accounts.append(node('h4','官方账号'));
      for(const row of rows){
        const line=node('div',null,'account-actions'),title=node('strong');
        title.textContent=row.name+' · '+(row.provider==='zai'?'Z.AI':'BigModel');
        line.append(title);
        if(row.canUseDesktop)line.append(button('切换到桌面端',()=>request('login-desktop',{id:row.id}),'primary'));
        else line.append(node('span','重新授权后可用于桌面端','account-muted'));
        if(row.inUse){
          line.append(node('span','官方远控已选用','account-muted'));
          if(row.canRefresh)line.append(button('更新授权',()=>{
            if(window.confirm(t('使用新授权连接官方远控？网关将先验证本机设备。')))request('login-apply',{id:row.id});
          }));
        }else{
          line.append(button('用于官方远控',()=>{
            if(window.confirm(t('切换官方远控使用的账号？网关将先验证本机设备。')))request('login-apply',{id:row.id});
          }),button('移除账号',()=>{
            if(window.confirm(t('从网关移除此账号？桌面端将保持登录。')))request('login-remove',{id:row.id});
          }));
        }
        accounts.append(line);
      }
      accounts.append(remoteStatus);
    }
    function stopTimer(){clearTimeout(timer);timer=null;}
    async function request(action,fields={}){
      const remoteAction=relay&&['login-apply','login-desktop','login-remove'].includes(action);
      const available=()=>remoteAction?!panel.disposed&&accounts.isConnected&&accounts.getClientRects().length:active();
      if(busy||!available())return;
      stopTimer();busy=true;loaded=active();failure='';message='';
      if(relay)text(remoteStatus,'');
      const current=++revision,generation=panel.generation;
      const valid=()=>current===revision&&generation===panel.generation&&available();
      render();
      try{
        const next=await panel.request({action,...fields});
        if(!valid()||action==='login-open')return;
        const previous=login;
        login={...next};
        if(relay){remoteRead=panel.value;remoteRows(login.accounts);}
        if(action==='login-status'&&!fields.id&&!pending()&&!previous.id&&
           (login.phase!=='complete'||relay||panel.value?.accounts?.some(row=>row.id===login.savedId)))login={};
        if(pending()){
          name.value=login.name||'';
          if(relay)method=login.loginMethod;
          if(action==='login-cancel')message='正在取消登录…';
          else if(login.canOpen&&opened!==login.id&&(action==='login-start'||previous.id===login.id&&opened==='pending')){
            opened=login.id;
            await panel.request({action:'login-open',id:login.id});
          }else if(action==='login-start')opened='pending';
        }else if(action==='login-desktop'){
          if(next.desktopApplied){
            message='桌面端已切换';
            await panel.refresh(false);
          }
        }else if(action==='login-apply'){
          message='已选择远控账号，可在连接设置中连接。';
          panel.remoteChanged?.();
        }else if(login.phase==='complete'&&(pendingPhase(previous.phase)||action==='login-start'||login.savedId&&!panel.value?.accounts?.some(row=>row.id===login.savedId))){
          name.value='';
          if(!relay){
            const result=await panel.read();
            if(valid()&&!panel.busy)panel.accept(result,false);
          }
        }
      }catch(error){
        if(valid())failure=action==='login-status'?'无法获取登录状态，请刷新后重试':error.message;
      }finally{
        if(current===revision){
          if(remoteAction)text(remoteStatus,failure||message);
          busy=false;render();
        }
      }
    }
    function render(){
      const waiting=pending(),disabled=busy||panel.busy||panel.loading||!panel.value;
      disable(name,disabled||waiting);disable(start,disabled||waiting);
      for(const btn of methods.children){
        disable(btn,disabled||waiting);
        btn.setAttribute('aria-pressed',String(btn.dataset.method===method));
      }
      for(const btn of accounts.querySelectorAll('button'))disable(btn,disabled||waiting);
      visible(start,!waiting);visible(cancel,waiting);visible(open,waiting&&!!login.canOpen);
      visible(refresh,!!failure);disable(open,busy);disable(cancel,busy);disable(refresh,busy);
      const messages={starting:'正在准备登录',checking:'正在核验登录…',cancelled:'登录已取消',
        waiting:provider==='claude'?'登录后只退出新开的 Claude 实例，网关将自动保存。':'在浏览器中完成授权，返回后可继续使用当前账号。',
        failed:login.error||'登录未完成，请重新添加',
        complete:relay?'已保存官方账号，当前登录保持不变。':'账号已保存，可在列表中切换。'};
      text(status,relay&&remoteStatus.textContent?'':failure||message||messages[login.phase]||'');
      if(!waiting||busy||!active()){stopTimer();return;}
      if(!timer)timer=setTimeout(()=>{
        timer=null;
        if(!document.hidden&&box.getClientRects().length)request('login-status',{id:login.id});
        else if(active())render();
      },failure?3500:1100);
    }
    function clear(){
      revision++;stopTimer();busy=loaded=false;failure=message=opened='';login={};name.value='';method='zai';
      if(relay){remoteRead=null;text(remoteStatus,'');loadRemotes();}
    }
    return {loadRemotes,sync:mode=>{
      visible(box,mode==='official');
      if(!active()){if(loaded)clear();return;}
      if(!loaded&&panel.value)request('login-status');
      else render();
    },clear};
  }

  function setupNativeApp(panel,local,guide){
    let busy=false,revision=0;
    const actions=node('div',null,'account-actions'),message=node('p',null,'account-muted');
    message.setAttribute('role','status');
    const open=button('打开客户端',async()=>{
      if(busy||panel.busy||panel.loading||panel.value?.readOnly||panel.disposed)return;
      const current=++revision;
      busy=true;sync();text(message,'正在处理…');
      try{
        const value=await panel.request({action:'open-client'});
        if(current===revision)text(message,value.launched?'已请求启动，请在原客户端登录。':'客户端已在运行，请在原客户端登录。');
      }catch(error){
        if(current===revision)text(message,error.message);
      }finally{if(current===revision){busy=false;sync();}}
    });
    const refresh=button('已登录，刷新',()=>{clear();panel.refresh(false);});
    actions.append(open,refresh);
    local.prepend(node('p',guide,'account-muted'),actions,message);
    function sync(){
      for(const button of [open,refresh])disable(button,busy||panel.loading||panel.busy||!panel.value);
    }
    function clear(){revision++;busy=false;message.textContent='';delete message.dataset.i18n;}
    return {sync,clear};
  }

  function setupCodex(panel){
    const mode=group('授权方式'),fields=node('div',null,'enroll-login');
    let method='chatgpt',lastLogin='',copied='',showResult=false;
    const syncMethod=value=>{
      method=value;
      for(const btn of mode.children)btn.setAttribute('aria-pressed',String(btn.dataset.method===method));
    };
    for(const [value,name] of [['chatgpt','浏览器登录'],['chatgptDeviceCode','设备码登录']]){
      const btn=button(name,()=>{
        showResult=false;syncMethod(value);sync('official');
      });
      btn.dataset.method=value;mode.append(btn);
    }
    syncMethod(method);
    panel.kind.hidden=true;panel.submit.classList.add('primary');
    panel.form.before(mode);
    panel.form.after(fields);
    const help=panel.loginBox.previousElementSibling;
    const request=panel.request;
    panel.request=value=>{
      if(value.action==='login')showResult=true;
      return request(value.action==='login'&&method==='chatgptDeviceCode'?{...value,loginMethod:method}:value);
    };
    panel.loginBox.classList.add('enroll-hidden');
    const loginStatus=node('p',null,'account-muted'),code=node('code'),actions=node('div',null,'account-actions');
    loginStatus.setAttribute('role','status');
    const copy=async action=>{
      const loginId=panel.value?.enrollment?.id;
      if(await panel.perform({action,loginId})&&panel.value?.enrollment?.id===loginId){
        copied=action;
        text(loginStatus,action==='copyLoginCode'?'设备码已复制':'登录链接已复制');
      }
    };
    const copyCode=button('复制设备码',()=>copy('copyLoginCode'));
    const copyLink=button('复制登录链接',()=>copy('copyLoginLink'));
    const open=button('打开官方登录',()=>panel.perform({action:'openLogin',loginId:panel.value.enrollment.id}),'primary');
    const cancel=button('取消登录',()=>panel.perform({action:'cancelLogin',loginId:panel.value.enrollment.id}));
    const challenge=node('div',null,'enroll-code');challenge.append(code,copyCode);
    actions.append(open,copyLink,cancel);fields.append(loginStatus,challenge,actions);
    function sync(active){
      const login=panel.value?.enrollment,phase=login?.phase;
      const pending=['starting','waiting'].includes(phase),waiting=phase==='waiting'&&!login.cancelled;
      if(pending){showResult=true;if(login.loginMethod)syncMethod(login.loginMethod);}
      const id=login?.id||'';
      if(lastLogin!==id)copied='';
      lastLogin=id;
      const device=method==='chatgptDeviceCode';
      const current=active==='official';
      visible(mode,current&&!pending);
      visible(fields,current);visible(help,active==='api');
      visible(panel.form,(current&&!pending)||active==='api');
      visible(panel.model.wrap,active==='api');visible(panel.modelMessage,active==='api');
      visible(panel.modelsButton,active==='api');
      visible(panel.cancelEdit,!!panel.editId||!!panel.importId);
      const status=showResult&&login?.cancelled?'登录已取消':pending?(!waiting?'正在准备登录':
        copied?(copied==='copyLoginCode'?'设备码已复制':'登录链接已复制'):
        device?'在官方登录页输入下方设备码。':'请在此电脑的浏览器完成官方登录'):
        showResult&&phase==='complete'?'账号已添加':showResult&&phase==='failed'?
        (login.loginMethod==='chatgptDeviceCode'?'设备码登录未完成，请重试或改用浏览器登录。':'登录未完成，请重新添加'):
        device?'在另一台设备上打开官方登录页并输入设备码。':'在这台电脑的浏览器中完成 ChatGPT 授权。';
      text(loginStatus,status);
      visible(challenge,waiting&&device&&!!login.userCode);
      const value=waiting&&device?login.userCode||'':'';
      if(code.textContent!==value)code.textContent=value;
      visible(copyLink,waiting);visible(open,waiting);visible(actions,pending&&!login?.cancelled);
      for(const btn of [copyCode,copyLink,open,cancel])disable(btn,panel.busy);
      text(panel.submit,current?(device?'获取设备码':'开始登录'):panel.importId?'保存配置':'保存 API 接入');
      return pending;
    }
    return {sync,clear:()=>{syncMethod('chatgpt');copied='';lastLogin='';showResult=false;code.textContent='';}};
  }

  function mount(panel){
    const codex=!!panel.addDetails,cli=!!panel.editorDetails;
    const provider=codex?'codex':panel.provider;
    const editor=panel.addDetails||panel.editorDetails||panel.apiDetails;
    if(!editor||editor.enrollment)return;
    const summary=editor.querySelector('summary');
    const fields=apiFields(panel),form=panel.form||panel.editor;
    const login=codex?setupCodex(panel):null;
    const cliSource=cli?setupCli(panel):null;
    const cliLogin=cli?setupClaudeLogin(panel):null;
    let authFile;
    const local=cliSource?.box||node('div',null,'enroll-native');
    if(!cli){
      const scan=codex?panel.scanSource.input.closest('details'):panel.scanDetails;
      scan.querySelector('summary').remove();
      local.append(...scan.childNodes);scan.remove();
      if(!codex){
        panel.scanDetails=local;
        panel.apiDetails.ontoggle=null;
        summary.onclick=null;
        if(provider==='deepseek')panel.importButton.onclick=()=>panel.importCurrent('official');
      }else{
        directory(panel.scanSource.input,panel);
        authFile=button('选择 auth.json',async()=>{
          const source=panel.scanSource.input.value;
          if(await panel.perform({action:'chooseAuthFile'})&&panel.value?.discovery?.loginFile&&editor.open){
            panel.scannedSource=source;
            panel.scanSelection=panel.scanCandidates()[0]?.id||'';
            panel.render();
          }
        });
        panel.scanButton.parentElement.append(authFile);
      }
      panel.rows.before(panel.management);
    }else panel.rows.before(editor);
    editor.classList.add('enroll-panel');
    editor.dataset.clientEditor='';
    secretControl(fields.key);
    const resetKey=bindDraftKey(fields);
    const options=group('添加方式');
    const preset=presets(provider,fields);
    form.before(preset);
    const api=button('API 配置',()=>select('api'));
    const official=button('官方账号',()=>select('official'));
    const native=button(cli?'从本机导入':codex?'本机配置':'当前接入',()=>select('native'));
    const json=button('导入配置',()=>select('json'));
    for(const [name,btn] of Object.entries({official,api,native,json}))btn.dataset.enroll=name;
    options.append(official,api,native,json);
    summary.after(options);
    const instructions={
      claude:'在 Claude Desktop 登录后保存当前接入。若使用网关模式，将保存当前 API。',
      antigravity:'先在 Antigravity 登录 Google 账号，再正常退出 App、CLI 和 IDE。',
      zcode:'先在 ZCode 登录，回到这里保存官方账号。',deepseek:'先在 DeepSeek 中登录，回到这里保存账号。'
    };
    const nativeApp=!cli&&!codex?setupNativeApp(panel,local,instructions[provider]):null;
    const platform=window.bridgeDesktop?.platform;
    const supported=provider==='antigravity'?platform==='darwin':provider!=='claude'||['darwin','win32'].includes(platform);
    const desktopLogin=nativeApp&&supported?setupDesktopLogin(panel,editor):null;
    const defaultMode=nativeApp&&!desktopLogin?'native':'official';
    official.hidden=defaultMode==='native';
    let active=defaultMode,editing='',pendingId='';
    const isEditing=()=>panel.editId||panel.importId||panel.editing?.id||'';
    const canImport=row=>editor.open&&editor.isConnected&&!editor.hidden&&!isEditing()&&!panel.busy&&!panel.loading&&
      active==='json'&&!!panel.value&&!panel.value.readOnly&&!panel.value.management?.external&&
      panel.value.capabilities?.addApi!==false&&(!codex||!panel.submit.disabled)&&
      (provider!=='zcode'||panel.value.capabilities?.apiFormats?.some(item=>item.value===row.apiFormat));
    async function save(payload){
      if(!payload||!canImport(payload))return false;
      const accounts=value=>(cli?value?.claude:value)?.accounts||[];
      const before=new Set(accounts(panel.value).map(item=>item.id));
      const generation=panel.generation;
      panel.busy=true;
      try{
        panel.render();
        const result=await panel.request(payload);
        if(generation!==panel.generation)return false;
        if(cli){panel.value=result;panel.apiResults.clear();}
        else panel.accept(result,false);
        return accounts(result).some(item=>item.id&&!before.has(item.id)&&item.kind==='api'&&item.name===payload.name&&
          (!cli||item.id===result.savedId));
      }catch{return false;}
      finally{
        payload.apiKey='';
        if(generation===panel.generation){
          if(cli)panel.setBusy(false);
          else panel.busy=false;
          panel.render();
          if(codex)panel.schedule();
        }
      }
    }
    const draft=importer(provider,{multiple:!codex&&!cli,cli,save,apply:(row,model)=>{
      if(!canImport(row))return false;
      select('api');fill(fields,row,model);
    }});
    if(cli)editor.append(cliLogin.box);
    editor.append(local,draft.box);
    function select(mode){
      if(mode!==active){draft.clear();hideKey(fields.key);}
      active=mode;
      if(codex&&['official','api'].includes(mode)){
        panel.kind.value=mode==='api'?'api':'chatgpt';panel.kind.onchange();
      }
      if(!codex&&!cli&&mode==='api'&&!panel.editing)panel.openEditor({kind:'api',api:{}});
      sync();
    }
    function sync(){
      const value=panel.value;
      const canAddApi=provider!=='antigravity'&&value?.capabilities?.addApi!==false;
      const edit=isEditing();
      const readonly=value?.readOnly||value?.management?.external||provider==='antigravity'&&value?.canImport!==true;
      const unavailable=!!(readonly||!canAddApi&&!edit&&value?.canImport===false);
      if(editor.hidden!==unavailable)editor.hidden=unavailable;
      if(editor.hidden){
        if(editor.open)editor.open=false;
        if(panel.hint)visible(panel.hint,true);
        return;
      }
      if(edit!==editing){
        editing=edit;draft.clear();hideKey(fields.key);resetKey();
        active=edit&&(!codex||panel.kind.value!=='chatgpt')?'api':defaultMode;
        if(edit)editor.scrollIntoView({block:'nearest'});
      }
      const loginState=value?.enrollment;
      const pending=codex&&['starting','waiting'].includes(loginState?.phase);
      if(pending&&pendingId!==(loginState.id||'pending')){
        pendingId=loginState.id||'pending';active='official';editor.open=true;
      }
      if(!pending)pendingId='';
      if(codex&&!pending&&active==='api'&&panel.kind.value!=='api')active='official';
      if(!canAddApi&&!edit&&active!=='native')active='official';
      if(panel.hint)visible(panel.hint,!!value?.readOnly);
      if(!editor.open){desktopLogin?.loadRemotes();return;}
      text(summary,edit?(codex&&panel.kind.value==='chatgpt'?'重新登录':'编辑接入'):'添加接入');
      visible(options,!edit&&(canAddApi||!!desktopLogin)&&!pending);
      if(api.hidden===canAddApi)api.hidden=json.hidden=!canAddApi;
      for(const b of options.children){
        b.setAttribute('aria-pressed',String(b.dataset.enroll===active));
        disable(b,panel.busy||draft.busy()||panel.loading&&!codex||pending);
      }
      draft.sync();
      visible(local,active==='native');
      visible(draft.box,active==='json');
      visible(preset,active==='api'&&!edit);
      if(codex){
        login.sync(active);
        visible(panel.saveCurrent,!editor.open);
        visible(panel.saveLogin,!editor.open);
        disable(authFile,panel.scanButton.disabled);
        visible(panel.saveScanButton,!value?.discovery?.loginFile);
        visible(panel.scanRows,panel.scannedSource===panel.scanSource.input.value);
      }
      else visible(cli?form:panel.editorRoot,active==='api');
      if(cli){
        visible(panel.modelSection,panel.editKind!=='rename');
        cliSource.update();cliLogin.sync(active);
      }
      if(!codex&&!cli){
        nativeApp.sync();desktopLogin?.sync(active);
        if(panel.importButton)text(panel.importButton,provider==='claude'&&value?.current?.kind==='api'?'保存当前 API':'保存当前账号');
      }
    }
    function clear(){
      draft.clear();hideKey(fields.key);fields.key.value='';resetKey();
      cliSource?.clear();cliLogin?.clear();login?.clear();nativeApp?.clear();desktopLogin?.clear();
      if(codex){
        panel.clearModels();panel.scanSource.input.value='';panel.scanSelection='';panel.scannedSource=null;
        if(isEditing()){panel.resetForm();panel.kind.onchange();}
      }else if(cli){
        panel.clearDraftModels();
        if(panel.editId)panel.resetForm();
      }else{
        panel.nameInput.value='';
        if(panel.editing)panel.closeEditor();
      }
      if(active==='json'||isEditing()||!codex)active=defaultMode;
      editing='';
    }
    editor.addEventListener('toggle',()=>{
      if(!editor.open)clear();
      else sync();
    });
    const controller=editor.enrollment={sync,reset:()=>{
      editor.open=false;clear();cliLogin?.clear(true);
      if(codex){panel.resetForm();panel.kind.onchange();panel.renameForm.hidden=true;active='official';pendingId='';}
      else if(cli)panel.form.reset();
    }};
    if(!codex&&!cli){
      const perform=panel.perform.bind(panel);
      panel.perform=async value=>{
        const saved=await perform(value);
        if(saved&&value.action==='import-current')editor.open=false;
        return saved;
      };
    }
    if(codex){
      const perform=panel.perform.bind(panel);
      panel.perform=async value=>{
        const ok=await perform(value);
        if(ok&&['addApi','import'].includes(value.action))editor.open=false;
        return ok;
      };
    }
    sync();return controller;
  }

  // WSL refreshes replace the form. Bind imports to this exact live entry and editor.
  function mountWsl(panel){
    const editor=panel.editor;
    if(!editor||editor.editing||editor.details.enrollment)return;
    const {details,fields}=editor;
    const tabs=group('添加方式'),form=details.querySelector('form');
    const resetKey=bindDraftKey(fields),preset=presets(panel.provider,fields,{wsl:true});
    const draft=importer(panel.provider,{multiple:false,apply:(row,model)=>{
      if(panel.editor!==editor||panel.busy||!details.open||!details.isConnected)return false;
      show(false);fill(fields,row,model);
    }});
    function show(importing){
      if(!importing)draft.clear();
      visible(form,!importing);visible(preset,!importing);visible(draft.box,importing);
      manual.setAttribute('aria-pressed',String(!importing));json.setAttribute('aria-pressed',String(importing));
    }
    const manual=button('API 配置',()=>show(false)),json=button('导入配置',()=>show(true));
    manual.dataset.enroll='api';json.dataset.enroll='json';
    tabs.append(manual,json);form.before(tabs,preset);form.after(draft.box);
    secretControl(fields.key);
    details.addEventListener('toggle',()=>{if(!details.open){show(false);hideKey(fields.key);fields.key.value='';resetKey();}});
    details.classList.add('enroll-panel');details.enrollment={reset:()=>{details.open=false;draft.clear();hideKey(fields.key);fields.key.value='';}};
    show(false);
  }
  return {mount,mountWsl};
})();
