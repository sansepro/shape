<script>
 import {onMount} from 'svelte';
 import {fade,fly,scale} from 'svelte/transition';
 import ToastStack from './ToastStack.svelte';
 import UserSettings from './UserSettings.svelte';
 import ThemeToggle from './ThemeToggle.svelte';
 import OtpInput from './OtpInput.svelte';
 const motion=ms=>typeof window!=='undefined'&&window.matchMedia('(prefers-reduced-motion: reduce)').matches?0:ms;
 import {Activity, ArrowDown, ArrowUp, ArrowLeft, ArrowRight, Check, ChevronRight, CircleAlert, Copy, Gauge, Layers3, LayoutDashboard, LogOut, Plus, RefreshCw, Search, Server, Settings2, ShieldCheck, ShieldOff, SlidersHorizontal, Trash2, Users, X, KeyRound, Pencil, ListFilter, Network, Clock3, History, MoreHorizontal, ChevronDown, Cpu, MemoryStick} from 'lucide-svelte';
 import {defaults,policyFields,modeLabel} from '../../shared/schema.js';
 import {HISTORY_OPTIONS,historyStep as historyStepValue} from '../../shared/history.js';
 import {shouldFetchHistory} from './history-requests.js';
 import Field from './Field.svelte';
 import Select from './Select.svelte';
 import {settingHeaderField,visibleSettingGroups,availableProfileFields,selectedProfileFields,addProfileField,removeProfileField,quotaWarnings} from './settings-layout.js';
 import Tags from './Tags.svelte';
 import HistoryChart from './HistoryChart.svelte';
 import AgentCard from './AgentCard.svelte';
 import Pagination from './Pagination.svelte';
 import {sortable} from './sortable.js';
 import {orderedRows} from './reorder.js';
 import {overviewMetrics} from './overview.js';
 import {compactCount,exactCount} from './format.js';
 import {AccountRequests,accountMetaKey,shouldFetchAccounts} from './account-requests.js';
 const nav=[{id:'overview',label:'Обзор',icon:LayoutDashboard},{id:'nodes',label:'Агенты',icon:Server},{id:'accounts',label:'Аккаунты',icon:Users},{id:'settings',label:'Настройки',icon:Settings2},{id:'rules',label:'Профили',icon:Layers3},{id:'exclusions',label:'Исключения',icon:ShieldOff},{id:'audit',label:'Журнал',icon:History}];
 let setupRequired=false,setupCode='',confirmPassword='',loginFactor=false,loginCode='',loginChallenge='',loginRecovery=false,loginOtpEpoch=0;
 let loading=true,authenticated=false,username='',password='',user='',loginError='',busy=false,refreshing=false,notice='',failure='';
 let page='overview',state={nodes:[],settings:[],rules:[],exclusions:[]},selectedId='',nodeDraft=null,nodeTab='overview',telemetry={users:{accounts:[],total:0},inbounds:{}},accountNode='',accountSearch='',nodeSearch='',exclusionsTags=[],webhookToken='',historyRows=[],historyMinutes=15,audit=[];
 let editor=null,credentials=null,editorError='',accountFilter='all',profileFieldKey='';
 $: availableFields=editor?.kind==='rules'?availableProfileFields(editor.data.values):[];
 $: activeFields=editor?.kind==='rules'?selectedProfileFields(editor.data.values):[];
 let overviewExpanded=false;
 let accountPage=1,accountSize=50,overviewPage=1,auditPage=1,accountLoaded=false;
 let historyEnd=0,historyStep=2000,deploymentInfo=null,navMore=false,deploymentSeq=0;
 let toasts=[],toastId=0,toastHover=false,toastTimers=new Map(),accountTimer;
 const historyRequests=new AccountRequests();
 let historyLastKey='',historyLastCheck=0,historyFailed=false;
 const accountRequests=new AccountRequests();
 let accountLoading=false,accountError='',accountViewId='',lastAccountKey='',snapshotKey='',lastAccountMeta='',lastAccountCheck=0,lastRuntimeEvent=0;
 const showToast=(message,type)=>{if(!message||!authenticated)return;const existing=toasts.find(t=>t.message===message&&t.type===type);if(existing)return;const id=++toastId;toasts=[{id,message,type},...toasts].slice(0,3);for(const [key,t] of toastTimers)if(!toasts.some(n=>n.id===key)){clearTimeout(t);toastTimers.delete(key)}scheduleToast(id);};
 function scheduleToast(id){clearTimeout(toastTimers.get(id));toastTimers.set(id,setTimeout(()=>{if(toastHover)scheduleToast(id);else dismissToast(id)},6500))}
 function dismissToast(id){clearTimeout(toastTimers.get(id));toastTimers.delete(id);toasts=toasts.filter(t=>t.id!==id);if(!toasts.length)toastHover=false}
 $: if(notice){showToast(notice,'good');notice=''}
 $: if(failure){showToast(failure,'bad');failure=''}
 const slicePage=(items,p,size)=>items.slice((Math.min(Math.max(1,p),Math.max(1,Math.ceil(items.length/size)))-1)*size,Math.min(Math.max(1,p),Math.max(1,Math.ceil(items.length/size)))*size);
 $: overviewNodes=slicePage(state.nodes,overviewPage,12);
 $: visibleAudit=slicePage(audit,auditPage,50);

 const num=(v,d=0)=>v!==undefined&&v!==null&&Number.isFinite(Number(v))?Number(v).toLocaleString('ru-RU',{maximumFractionDigits:d}):'—';
 const rate=(v)=>num(Number(v)/1000,1);
 const percent=v=>Math.max(0,Math.min(100,Number(v)||0));
 const when=v=>v?new Date(v).toLocaleString('ru-RU',{dateStyle:'short',timeStyle:'short'}):'—';
 const speed=(s,key)=>{const v=s?.[key==='load_down_pct'?'measured_down_kbit':'measured_up_kbit'];return typeof v==='number'&&Number.isFinite(v)?v/1000:null};
 const status=n=>!n.enabled?['Доступ отозван','muted']:!n.enrolled?['Регистрация','muted']:!n.online?['Не в сети','muted']:n.error?['Ошибка','bad']:n.applied_revision!==n.desired_revision?['Синхронизация','warn']:n.status?.healthy===false?['Ошибка узла','bad']:['В сети','good'];
 const shapeState=v=>({Normal:'Норма',Ramp:'Снижение',Limited:'Ограничен',Recovery:'Возврат'})[v]||'—';
 const shapeColor=v=>({Normal:'good',Ramp:'warn',Limited:'bad',Recovery:'info'})[v]||'muted';
 const clone=v=>JSON.parse(JSON.stringify(v));
 const byId=(list,id)=>list.find(x=>x.id===id);
 const nameOf=(list,id)=>byId(list,id)?.name||'—';
 $: selected=byId(state.nodes,selectedId);
 $: online=state.nodes.filter(n=>n.online);
 function countUsage(nodes){const settings=new Map(),rules=new Map();for(const n of nodes){settings.set(n.setting_id,(settings.get(n.setting_id)||0)+1);for(const p of n.profiles||[])if(p.rule_id)rules.set(p.rule_id,(rules.get(p.rule_id)||0)+1)}return {settings,rules}}
 $: usage=countUsage(state.nodes);
 let sortPreview=null,sortPending=false;
 const idsOf=rows=>rows.map(v=>v.id);
 function previewOrder(kind,ids){sortPreview=ids?{kind,ids}:null}
 function orderOptions(kind,rows,disabled){return {ids:idsOf(rows),disabled,preview:ids=>previewOrder(kind,ids),commit:(base,order)=>commitOrder(kind,base,order)}}
 async function commitOrder(kind,base,order){
   if(sortPending||busy){sortPreview=null;return}
   sortPending=true;
   try{const r=await api('/order','PUT',{kind,base,order});if(authenticated){state={...state,[kind]:orderedRows(state[kind],r.order)};notice='Порядок сохранён'}}
   catch(e){failure=e.message}
   finally{sortPreview=null;sortPending=false;await refresh()}
 }
 $: nodeRows=orderedRows(state.nodes,sortPreview?.kind==='nodes'?sortPreview.ids:null).filter(n=>n.name.toLocaleLowerCase().includes(nodeSearch.trim().toLocaleLowerCase()));
 $: catalogRows=(page==='settings'||page==='rules')?orderedRows(state[page],sortPreview?.kind===page?sortPreview.ids:null):[];
 $: metrics=overviewMetrics(state.nodes);
 const gib=v=>v==null?'—':num(v/1073741824,1);
 $: totalUsers=online.reduce((a,n)=>a+(Number(n.status?.unique_accounts)||0),0);
 $: totalFlows=online.reduce((a,n)=>a+(Number(n.status?.flows)||0),0);
 $: down=online.reduce((a,n)=>a+(speed(n.status,'load_down_pct')||0),0);
 $: up=online.reduce((a,n)=>a+(speed(n.status,'load_up_pct')||0),0);
 $: accountRows=telemetry.users?.accounts||[];
 $: title=page==='user'?'Аккаунт':page==='node'?(selected?.name||'Агент'):(nav.find(n=>n.id===page)?.label||'Обзор');
 async function api(path,method='GET',data,signal){const r=await fetch('/api'+path,{method,headers:data===undefined?{}:{'Content-Type':'application/json'},body:data===undefined?undefined:JSON.stringify(data),credentials:'same-origin',cache:'no-store',signal});let value;try{value=await r.json()}catch{throw Error('Недоступен Controller')}if(signal?.aborted)throw Error('Запрос отменён');if(!r.ok){if(r.status===401&&!path.startsWith('/login')){authenticated=false;username='';state={nodes:[],settings:[],rules:[],exclusions:[]};telemetry={users:{accounts:[],total:0}};editor=null;credentials=null;nodeDraft=null;deploymentInfo=null;toasts=[];toastHover=false;deploymentSeq++;resetAccountView();resetHistoryView();exclusionsLoaded=false;webhookLoaded=false;}throw Object.assign(Error(value.error||`HTTP ${r.status}`),{status:r.status})}return value}
 const paths={overview:'/overview',nodes:'/agents',accounts:'/accounts',settings:'/settings',rules:'/rules',exclusions:'/exclusions',audit:'/audit',user:'/user'};
 const tabs=['overview','profiles','accounts','connection','diagnostics'];
 function draft(n){return n?clone({name:n.name,setting_id:n.setting_id,profiles:n.profiles,webhook_token:n.webhook_token||''}):null}
 function readRoute(){const parts=location.pathname.split('/').filter(Boolean);let next=Object.keys(paths).find(k=>paths[k]==='/'+parts[0])||'overview';let id='',sub='overview';if(parts[0]==='agents'&&parts[1]){next='node';id=parts[1];sub=tabs.includes(parts[2])?parts[2]:'overview'}const changed=page!==next||selectedId!==id;if(changed||nodeTab!==sub){resetHistoryView();resetAccountView();accountSearch='';accountFilter='all';accountPage=1;deploymentInfo=null;deploymentSeq++;navMore=false} if(changed){historyRows=[];historyEnd=0;auditPage=1;nodeDraft=draft(byId(state.nodes,id));if(next==='exclusions')exclusionsTags=[...state.exclusions];if(next==='settings')webhookToken=state.webhook_default_token||''}page=next;selectedId=id;nodeTab=sub;if(next==='accounts'&&!accountNode)accountNode=state.nodes[0]?.id||'';}
 function push(path){if(location.pathname!==path)history.pushState({},'',path);readRoute();refresh();loadAccounts();loadHistory();loadDeployment()}
 function accountTarget(){return page==='node'&&nodeTab==='accounts'?selectedId:page==='accounts'?accountNode:''}
 function resetAccountView(){accountRequests.cancel();clearTimeout(accountTimer);accountTimer=null;accountLoaded=false;accountLoading=false;accountError='';accountViewId='';lastAccountKey='';snapshotKey='';lastAccountMeta='';lastAccountCheck=0;telemetry={users:{accounts:[],total:0}}}
 function loadAccounts(force=false){
   const id=accountTarget();if(!authenticated||!id||document.hidden||accountTimer)return;
   if(accountViewId!==id){resetAccountView();accountViewId=id}
   const params=new URLSearchParams({page:String(accountPage),size:String(accountSize),q:accountSearch,mode:accountFilter});
   const key=id+'?'+params;const meta=byId(state.nodes,id)?.accounts_meta;
   if(accountRequests.active?.key===key)return accountRequests.active.promise;
   if(!force&&!shouldFetchAccounts({key,lastKey:lastAccountKey,meta,lastMeta:lastAccountMeta,lastCheck:lastAccountCheck,now:Date.now(),eventsOnline,lastEvent:lastRuntimeEvent,pending:telemetry.pending,failed:!!accountError}))return;
   if(key===snapshotKey&&telemetry.has_snapshot&&telemetry.revision)params.set('since',telemetry.revision);
   accountLoading=true;lastAccountCheck=Date.now();
   return accountRequests.run(key,signal=>api(`/nodes/${id}/telemetry?${params}`,'GET',undefined,signal),t=>{
     if(!authenticated||accountTarget()!==id)return;
     // A heartbeat can omit unchanged rows. A complete empty snapshot is still a valid result.
     if(t.unchanged)telemetry={...telemetry,...t};else telemetry=t;
     accountLoaded=true;accountError='';lastAccountKey=key;snapshotKey=t.has_snapshot?key:'';lastAccountMeta=accountMetaKey(meta);lastAccountCheck=Date.now();
     if(t.has_snapshot&&t.users?.page)accountPage=t.users.page;
   },e=>{accountLoaded=true;accountError=e.message;lastAccountKey=key;lastAccountCheck=Date.now()},()=>{accountLoading=false});
 }
 function accountChanged(){accountRequests.cancel();accountLoading=true;accountError='';accountPage=1;lastAccountKey='';clearTimeout(accountTimer);accountTimer=setTimeout(()=>{accountTimer=null;loadAccounts(true)},180)}
 function changeAccountPage(p){accountRequests.cancel();accountPage=p;lastAccountKey='';loadAccounts(true)}
 function changeAccountSize(n){accountSize=n;accountChanged()}
 function resetHistoryView(clear=true){historyRequests.cancel();historyLastKey='';historyLastCheck=0;historyFailed=false;if(clear){historyRows=[];historyEnd=0;historyStep=historyStepValue(historyMinutes)}}
 function changeHistoryPeriod(minutes){historyMinutes=minutes;resetHistoryView();loadHistory()}
 function loadHistory(){
   const id=selectedId,minutes=historyMinutes;
   if(!authenticated||page!=='node'||nodeTab!=='overview'||!byId(state.nodes,id)||document.hidden)return;
   const key=`${id}:${minutes}`;
   if(historyRequests.active?.key===key)return historyRequests.active.promise;
   if(!shouldFetchHistory({key,lastKey:historyLastKey,minutes,now:Date.now(),lastCheck:historyLastCheck,failed:historyFailed}))return;
   historyLastKey=key;historyLastCheck=Date.now();
   return historyRequests.run(key,signal=>api(`/nodes/${id}/history?minutes=${minutes}`,'GET',undefined,signal),h=>{
     if(!authenticated||page!=='node'||nodeTab!=='overview'||selectedId!==id||historyMinutes!==minutes)return;
     historyRows=h.rows;historyEnd=h.end;historyStep=h.step;historyFailed=false;
   },e=>{historyFailed=true;historyLastCheck=Date.now();failure=e.message});
 }
 async function loadDeployment(){const id=selectedId;if(!authenticated||page!=='node'||nodeTab!=='connection'||!byId(state.nodes,id))return;const seq=++deploymentSeq;try{const d=await api(`/nodes/${id}/deployment`);if(authenticated&&seq===deploymentSeq&&selectedId===id&&nodeTab==='connection')deploymentInfo=d}catch(e){if(seq===deploymentSeq)failure=e.message}}
 $: connectionConfig=selected&&deploymentInfo?.id===selected.id?deploymentInfo:null;
 async function refresh(){if(!authenticated||refreshing||document.hidden||page==='user')return;refreshing=true;try{const incoming=await api('/state'+(state.generation?'?generation='+encodeURIComponent(state.generation):''));if(!authenticated)return;if(incoming.runtime){const runtime=new Map(incoming.nodes.map(n=>[n.id,n]));state={...state,nodes:state.nodes.map(n=>({...n,...runtime.get(n.id)}))}}else{state=incoming;deploymentInfo=null;}if(page==='node'&&!nodeDraft)nodeDraft=draft(byId(state.nodes,selectedId));if(page==='accounts'&&!accountNode)accountNode=state.nodes[0]?.id||'';if(page==='accounts'&&accountNode&&!byId(state.nodes,accountNode)){accountNode=state.nodes[0]?.id||'';resetAccountView();accountPage=1}if(page==='exclusions'&&!exclusionsLoaded){exclusionsTags=[...state.exclusions];exclusionsLoaded=true}if(page==='settings'&&!webhookLoaded){webhookToken=state.webhook_default_token||'';webhookLoaded=true}loadAccounts();await Promise.all([loadHistory(),loadDeployment(),page==='audit'?api('/audit').then(v=>audit=v):Promise.resolve()]);}catch(e){failure=e.message}finally{refreshing=false}}
 let exclusionsLoaded=false,webhookLoaded=false;
 let eventsSource=null,eventsOnline=false;
 function stopEvents(){eventsSource?.close();eventsSource=null;eventsOnline=false}
 function startEvents(){if(!authenticated||document.hidden||eventsSource)return;const source=new EventSource('/api/events');eventsSource=source;source.onopen=()=>{if(eventsSource===source)eventsOnline=true};source.onerror=()=>{if(eventsSource===source)eventsOnline=false};source.addEventListener('runtime',e=>{if(eventsSource!==source||!authenticated||document.hidden)return;try{const data=JSON.parse(e.data);lastRuntimeEvent=Date.now();if(data.generation!==state.generation)refresh();if(page==='user')return;const runtime=new Map(data.nodes.map(n=>[n.id,n]));state={...state,nodes:state.nodes.map(n=>({...n,...runtime.get(n.id)}))};if(!refreshing)loadHistory();}catch{stopEvents()}})}
 $: if(authenticated){startEvents()}else{stopEvents()}

 onMount(()=>{const pop=()=>{exclusionsLoaded=false;webhookLoaded=false;readRoute();refresh();loadAccounts();loadHistory();loadDeployment()};window.addEventListener('popstate',pop);(async()=>{try{const init=await api('/setup');setupRequired=init.required;if(!setupRequired){const s=await api('/session');user=s.user;authenticated=true;readRoute();await refresh()}}catch(e){if(e.message!=='Требуется авторизация')loginError=e.message}finally{loading=false}})();const visibility=()=>{if(document.hidden){stopEvents();accountRequests.cancel();resetHistoryView(false);accountLoading=false}else{startEvents();refresh();loadAccounts(true);loadHistory()}};document.addEventListener('visibilitychange',visibility);const t=setInterval(()=>{if(!eventsOnline){startEvents();refresh()}},3000);const accountTick=setInterval(loadAccounts,500),historyTick=setInterval(loadHistory,2000);return()=>{stopEvents();accountRequests.cancel();historyRequests.cancel();clearInterval(historyTick);clearInterval(accountTick);document.removeEventListener('visibilitychange',visibility);clearInterval(t);clearTimeout(accountTimer);for(const timer of toastTimers.values())clearTimeout(timer);window.removeEventListener('popstate',pop)}});
 function resetLoginFactor(){loginFactor=false;loginCode='';loginChallenge='';loginRecovery=false;loginOtpEpoch++}
 async function finishLogin(r){resetLoginFactor();user=r.user;password='';confirmPassword='';setupCode='';setupRequired=false;authenticated=true;readRoute();await refresh()}
 async function login(){if(busy)return;busy=true;loginError='';try{if(setupRequired&&password!==confirmPassword)throw Error('Пароли не совпадают');const r=setupRequired?await api('/setup','POST',{username,password,code:setupCode,public_url:location.origin}):await api('/login','POST',{username,password});if(r.requires_totp){loginChallenge=r.challenge;loginFactor=true;loginRecovery=false;loginCode='';password='';loginOtpEpoch++;return}await finishLogin(r)}catch(e){loginError=e.message}finally{busy=false}}
 async function loginTotp(code=loginCode){if(busy||!loginChallenge||!(loginRecovery?/^[0-9a-f]{20}$/i.test(code):/^\d{6}$/.test(code)))return;busy=true;loginError='';try{const r=await api('/login/totp','POST',{challenge:loginChallenge,code});await finishLogin(r)}catch(e){loginError=e.message;if(e.status===410)resetLoginFactor();else{loginCode='';loginOtpEpoch++}}finally{busy=false}}
 function changeLoginMethod(){if(busy)return;loginRecovery=!loginRecovery;loginCode='';loginError='';loginOtpEpoch++}
 function backToLogin(){if(busy)return;const challenge=loginChallenge;resetLoginFactor();loginError='';if(challenge)api('/login/cancel','POST',{challenge}).catch(()=>{})}
 async function logout(){try{await api('/logout','POST')}catch{}authenticated=false;username='';password='';resetLoginFactor();resetAccountView();resetHistoryView();state={nodes:[],settings:[],rules:[],exclusions:[]};editor=null;credentials=null;selectedId='';nodeDraft=null;historyRows=[];accountNode='';deploymentInfo=null;toasts=[];toastHover=false;deploymentSeq++;for(const t of toastTimers.values())clearTimeout(t);toastTimers.clear();exclusionsLoaded=false;webhookLoaded=false;telemetry={users:{accounts:[],total:0}}}
 function go(id){navMore=false;exclusionsLoaded=false;webhookLoaded=false;push(paths[id]||'/overview')}
 function openNode(n){push(`/agents/${n.id}/overview`)}
 function addProfile(){if(nodeDraft.profiles.length>=256)return;nodeDraft={...nodeDraft,profiles:[...nodeDraft.profiles,{id:crypto.randomUUID(),name:'',tag:'',rule_id:null}]}}
 function changeProfile(id,key,value){nodeDraft={...nodeDraft,profiles:nodeDraft.profiles.map(p=>p.id===id?{...p,[key]:value}:p)}}
 function removeProfile(id){nodeDraft={...nodeDraft,profiles:nodeDraft.profiles.filter(p=>p.id!==id)}}
 function effective(p,key,settingId,current){return byId(current.rules,p.rule_id)?.values?.[key]??byId(current.settings,settingId)?.values?.[key]??defaults[key]}
 async function run(fn,message='Сохранено'){if(busy||sortPending)return false;busy=true;failure='';notice='';try{await fn();notice=message;await refresh();return true}catch(e){failure=e.message;return false}finally{busy=false}}
 async function saveNode(){if(!nodeDraft)return;const old=byId(state.nodes,selectedId);if(old&&nodeDraft.webhook_token!==old.webhook_token&&!confirm('Сменить токен агента? Обновите правило Xray.'))return;await run(()=>api(`/nodes/${selectedId}`,'PUT',nodeDraft),'Конфигурация сохранена')}
 function edit(kind,item=null){if(sortPending)return;editorError='';profileFieldKey='';if(kind==='nodes'){editor={kind,id:null,data:{name:'',setting_id:state.settings[0]?.id||''}};return}editor={kind,id:item?.id||null,data:kind==='settings'?{name:item?.name||'',values:{...defaults,...clone(item?.values||{})},exclusions:[...(item?.exclusions||[])]}:{name:item?.name||'',values:clone(item?.values||{})}}}
 function fieldChange(k,v){editor={...editor,data:{...editor.data,values:{...editor.data.values,[k]:v}}}}
 function addRuleField(){if(!profileFieldKey||editor?.kind!=='rules')return;editor={...editor,data:{...editor.data,values:addProfileField(editor.data.values,profileFieldKey)}};profileFieldKey=''}
 function removeRuleField(key){editor={...editor,data:{...editor.data,values:removeProfileField(editor.data.values,key)}}}
  async function saveEditor(){if(busy||!editor)return;busy=true;editorError='';try{const e=editor;const data=e.data;const r=await api(`/${e.kind}${e.id?'/'+e.id:''}`,e.id?'PUT':'POST',data);editor=null;if(e.kind==='nodes'){credentials=r;}notice='Сохранено';await refresh()}catch(e){editorError=e.message}finally{busy=false}}
 async function del(kind,item){if(kind==='settings'&&state.settings.length<=1)return;if(!confirm(`Удалить «${item.name}»?`))return;await run(()=>api(`/${kind}/${item.id}`,'DELETE'),'Удалено')}
 async function reissue(){if(!confirm('Отозвать текущий сертификат и выпустить токен?'))return;await run(async()=>{credentials=await api(`/nodes/${selectedId}/reissue`,'POST');deploymentInfo=null},'Токен выпущен')}
 async function revoke(){if(!confirm('Отозвать доступ агента? Локальный шейпинг продолжится.'))return;await run(()=>api(`/nodes/${selectedId}/revoke`,'POST'),'Доступ отозван')}
 async function deleteNode(n=selected){if(!n||!confirm(`Удалить «${n.name}»? Локальный шейпинг продолжится.`))return;if(await run(()=>api(`/nodes/${n.id}`,'DELETE'),'Агент удалён')){if(selectedId===n.id)go('nodes')}}
 async function copy(value){try{await navigator.clipboard.writeText(value);notice='Скопировано'}catch{failure='Не удалось скопировать'}}
 function route(n){const s=byId(state.settings,n.setting_id)?.values||defaults;return JSON.stringify({network:'tcp,udp',webhook:{url:s.event_backend==='unix'?`${s.unix_socket}:/api/connection`:`http://127.0.0.1:${s.webhook_port}/api/connection`,headers:{'X-API-Key':n.effective_webhook_token},deduplication:0},outboundTag:'DIRECT'},null,2)}
 function compose(c){return c.compose}
 function tab(t){push(`/agents/${selectedId}/${t}`)}
 function saveWebhook(){if(confirm('Сменить общий токен? Обновите Xray на агентах без индивидуального токена.'))run(()=>api('/webhook','PUT',{token:webhookToken}),'Токен сохранён')}
 function generateToken(){webhookToken=Array.from(crypto.getRandomValues(new Uint8Array(32)),b=>b.toString(16).padStart(2,'0')).join('')}
</script>

<svelte:window on:keydown={e=>{if(e.key==='Escape'){navMore=false;if(!busy){editor=null;credentials=null}}}} on:click={e=>{if(navMore&&!e.target?.closest?.('.dock'))navMore=false}}/>

{#if loading}
 <div class="splash" role="status" aria-label="Загрузка"><span class="spinner"></span></div>
{:else if !authenticated}
 <div class="login-layout" in:fade={{duration:motion(150)}}>
  <div class="login-theme"><ThemeToggle/></div>
  
  <div class="login-box" class:factor-login={loginFactor}>
   {#if loginFactor&&!setupRequired}
    <div class="factor-login-step" in:fade={{duration:motion(160)}}>
     <div class="factor-icon"><ShieldCheck size={25}/></div>
     <div class="login-heading"><h1>Двухфакторная<br/>аутентификация</h1><p class="muted">{loginRecovery?'Введите резервный код':'Введите код из приложения'}</p></div>
     <form class="login-form" on:submit|preventDefault={()=>loginTotp()}>
      {#if loginRecovery}<label class="field"><span class="field-label">Резервный код</span><input bind:value={loginCode} autocomplete="off" maxlength="20" spellcheck="false" disabled={busy} required/></label>
      {:else}{#key loginOtpEpoch}<OtpInput bind:value={loginCode} disabled={busy} onComplete={loginTotp}/>{/key}{/if}
      {#if loginError}<div class="alert bad" role="alert"><CircleAlert size={16}/>{loginError}</div>{/if}
      <button class="primary login-button" type="submit" disabled={busy||(loginRecovery?!/^[0-9a-f]{20}$/i.test(loginCode):loginCode.length!==6)}>{#if busy}<span class="spinner small-spinner"></span>Проверка…{:else}Войти<ArrowRight size={18}/>{/if}</button>
     </form>
     <div class="factor-login-links"><button class="text-button" disabled={busy} on:click={changeLoginMethod}>{loginRecovery?'Использовать код 2FA':'Использовать резервный код'}</button><button class="text-button" disabled={busy} on:click={backToLogin}><ArrowLeft size={15}/>Назад</button></div>
    </div>
   {:else}
   <div class="login-heading"><span class="eyebrow"><span class="status-dot good"></span> CONTROLLER</span><h1>{setupRequired?'Регистрация':'Вход'}</h1></div>
   <form on:submit|preventDefault={login} class="login-form" class:setup-form={setupRequired}>
    <label class="field"><span class="field-label">Логин</span><input autocomplete="username" bind:value={username} on:input={()=>{loginFactor=false;loginCode=''}} required/></label>
    <label class="field"><span class="field-label">Пароль</span><input type="password" autocomplete={setupRequired?'new-password':'current-password'} minlength={setupRequired?16:undefined} bind:value={password} on:input={()=>{loginFactor=false;loginCode=''}} required/></label>
    {#if setupRequired}
     <label class="field"><span class="field-label">Повторите пароль</span><input type="password" autocomplete="new-password" bind:value={confirmPassword} required minlength="16"/></label>
     <label class="field"><span class="field-label">Код установки · docker logs shape-controller</span><input type="password" autocomplete="off" bind:value={setupCode} required minlength="64" maxlength="64"/></label>
     <p class="muted">Agent подключается через HTTPS-домен панели.</p>
    {/if}
    {#if loginError}<div class="alert bad"><CircleAlert size={16}/>{loginError}</div>{/if}
    <button class="primary login-button" type="submit" disabled={busy}>{busy?'Сохранение…':setupRequired?'Создать администратора':'Войти'}<ArrowRight size={18}/></button>
   </form>
   {/if}
  </div>

 </div>
{:else}
 <div class="shell">
  <main>
   <header class="topbar"><div class="breadcrumb"><a href="/overview" class="wordmark" on:click={e=>{if(!e.ctrlKey&&!e.metaKey&&!e.shiftKey&&!e.altKey){e.preventDefault();go('overview')}}}>shape</a><ChevronRight size={14}/>{#if page==='node'}<button class="text-button" on:click={()=>go('nodes')}>Агенты</button><ChevronRight size={14}/>{/if}<strong>{title}</strong></div><div class="top-actions"><ThemeToggle/><button class="icon-button" title="Обновить" on:click={()=>{refresh();loadAccounts(true)}} disabled={refreshing}><RefreshCw size={17} class={refreshing?'spin':''}/></button><a class="user-link" href="/user" title="Аккаунт" aria-label="Настройки аккаунта" on:click={e=>{if(!e.ctrlKey&&!e.metaKey&&!e.shiftKey&&!e.altKey){e.preventDefault();go('user')}}}><div class="avatar">{user.slice(0,1).toUpperCase()}</div><span class="admin-name">{user}</span></a></div><button class="icon-button" title="Выйти" aria-label="Выйти" on:click={logout}><LogOut size={17}/></button></header>
   <nav class="desktop-nav" aria-label="Навигация">{#each nav as item}<a href={paths[item.id]} class:active={page===item.id||(item.id==='nodes'&&page==='node')} aria-current={page===item.id||(item.id==='nodes'&&page==='node')?'page':undefined} on:click={e=>{if(e.button===0&&!e.metaKey&&!e.ctrlKey&&!e.shiftKey&&!e.altKey){e.preventDefault();go(item.id)}}}><span class="dock-icon"><svelte:component this={item.icon} size={19} strokeWidth={1.7}/></span><span>{item.label}</span></a>{/each}</nav>
   {#key page+":"+selectedId+":"+nodeTab}
   <div class="content" in:fly={{y:5,duration:motion(180)}}>
    {#if page==='overview'}
     <div class="page-heading"><div><div class="eyebrow">Мониторинг</div><h1>Обзор</h1></div><div class="actions overview-actions"><button type="button" class="overview-toggle" aria-expanded={overviewExpanded} aria-controls="overview-statistics" on:click={()=>overviewExpanded=!overviewExpanded}><span>{overviewExpanded?'Свернуть':'Ещё статистика'}</span><ChevronDown size={16} class={overviewExpanded?'expanded':''}/></button><button class="secondary" on:click={()=>go('nodes')}><Server size={17}/>Агенты<ArrowRight size={15}/></button></div></div>
     <div class="stat-grid" id="overview-statistics">
      <section class="stat"><div class="stat-label"><Server size={17}/>Агенты</div><div class="stat-value">{online.length}<span> / {state.nodes.length}</span></div><div class="stat-foot"><span class="status-dot good"></span>В сети</div></section>
      <section class="stat"><div class="stat-label"><Users size={17}/>Аккаунты</div><div class="stat-value" title={exactCount(totalUsers)}>{compactCount(totalUsers)}</div><div class="stat-foot">Сумма по агентам</div></section>
      <section class="stat"><div class="stat-label"><Network size={17}/>Соединения</div><div class="stat-value" title={exactCount(totalFlows)}>{compactCount(totalFlows)}</div><div class="stat-foot">Управляемые TCP</div></section>
      <section class="stat"><div class="stat-label"><Activity size={17}/>Канал</div><div class="traffic-value"><ArrowDown size={17}/>{num(down,1)}<small>Мбит/с</small></div><div class="traffic-value upload"><ArrowUp size={17}/>{num(up,1)}<small>Мбит/с</small></div></section>
      {#if overviewExpanded}
      <section class="stat"><div class="stat-label"><ShieldCheck size={17}/>Синхронизация</div><div class="stat-value">{metrics.synced}<span> / {metrics.online}</span></div><div class="stat-foot">Применена актуальная ревизия</div></section>
      <section class="stat"><div class="stat-label"><Server size={17}/>Не в сети</div><div class="stat-value">{num(metrics.offline)}</div><div class="stat-foot">Регистрация: {metrics.unregistered} · Отозвано: {metrics.revoked}</div></section>
      <section class="stat"><div class="stat-label"><Cpu size={17}/>ЦП хостов</div><div class="stat-value">{num(metrics.cpu,1)}<span>{metrics.cpu==null?'':'%'}</span></div><div class="stat-foot">{metrics.cores||'—'} ядер · {metrics.cpuCount} узл.</div></section>
      <section class="stat"><div class="stat-label"><MemoryStick size={17}/>Память хостов</div><div class="stat-value">{gib(metrics.ramUsed)}<span>{metrics.ramTotal==null?'':' / '+gib(metrics.ramTotal)+' ГиБ'}</span></div><div class="stat-foot">Использовано / Всего · {metrics.ramCount} узл.</div></section>
      <section class="stat"><div class="stat-label"><Activity size={17}/>Webhook-события</div><div class="stat-value" title={exactCount(metrics.received)}>{compactCount(metrics.received)}</div><div class="stat-foot">Отклонено запросов: <span title={exactCount(metrics.rejected)}>{compactCount(metrics.rejected)}</span></div></section>
      <section class="stat"><div class="stat-label"><SlidersHorizontal size={17}/>Ограничения</div><div class="stat-value" title={exactCount(metrics.limited)}>{compactCount(metrics.limited)}</div><div class="stat-foot">Снижение: <span title={exactCount(metrics.ramp)}>{compactCount(metrics.ramp)}</span> · Направления</div></section>
      <section class="stat"><div class="stat-label"><Activity size={17}/>Очередь событий</div><div class="stat-value" title={exactCount(metrics.queue)}>{compactCount(metrics.queue)}</div><div class="stat-foot">Потери: <span title={exactCount(metrics.dropped)}>{compactCount(metrics.dropped)}</span></div></section>
      <section class="stat"><div class="stat-label"><CircleAlert size={17}/>Ошибки</div><div class="stat-value" title={exactCount(metrics.errors)}>{compactCount(metrics.errors)}</div><div class="stat-foot">Накоплено · Dry-run: {metrics.dry}</div></section>
      {/if}
     </div>
     <section><div class="page-heading compact-heading"><h2>Агенты <span class="muted">{state.nodes.length}</span></h2><button class="secondary small" on:click={()=>edit('nodes')}><Plus size={16}/>Добавить</button></div><div class="agent-grid">{#each overviewNodes as n (n.id)}<AgentCard node={n} condition={status(n)} onOpen={()=>openNode(n)}/>{:else}<div class="panel empty">Нет агентов</div>{/each}</div>{#if state.nodes.length>12}<Pagination page={overviewPage} total={state.nodes.length} size={12} onPage={p=>overviewPage=p}/>{/if}</section>
    {:else if page==='nodes'}
     <div class="page-heading"><div><div class="eyebrow">Мониторинг</div><h1>Агенты <span class="heading-count">{state.nodes.length}</span></h1></div><button class="primary" on:click={()=>edit('nodes')}><Plus size={18}/>Добавить агента</button></div>
     <section class="panel"><div class="panel-heading"><div class="search"><Search size={17}/><input placeholder="Поиск агента" bind:value={nodeSearch} /></div><div class="grow"></div><span class="agent-state good">{online.length} в сети</span></div>
      <div class="agent-grid padded" use:sortable={orderOptions('nodes',state.nodes,busy||sortPending||!!nodeSearch.trim())}>{#each nodeRows as n (n.id)}<AgentCard node={n} condition={status(n)} onOpen={()=>openNode(n)} onDelete={()=>deleteNode(n)} disabled={busy||sortPending} sortableCard={true}/>{:else}<div class="empty">Нет агентов</div>{/each}</div>
     </section>
    {:else if page==='node'&&selected&&nodeDraft}
     <div class="page-heading node-heading"><div><button class="text-button back" on:click={()=>go('nodes')}><ArrowLeft size={15}/>Агенты</button><h1>{selected.name}</h1><span class={'agent-state '+status(selected)[1]}>{status(selected)[0]}</span></div><div class="actions"><button class="icon-button danger" title="Удалить агента" aria-label="Удалить агента" disabled={busy} on:click={()=>deleteNode()}><Trash2 size={17}/></button><button class="secondary" title="Синхронизировать" aria-label="Синхронизировать" disabled={busy||!selected.online} on:click={()=>run(()=>api(`/nodes/${selectedId}/retry`,'POST'),'Ревизия отправлена')}><RefreshCw size={16}/><span class="action-label">Синхронизировать</span></button><button class="primary" title="Сохранить" aria-label="Сохранить" disabled={busy} on:click={saveNode}><Check size={17}/><span class="action-label">Сохранить</span></button></div></div>
     {#if selected.error}<div class="alert bad"><CircleAlert size={16}/>{selected.error}</div>{/if}
     <div class="stat-grid node-stats"><section class="stat"><div class="stat-label"><Activity size={17}/>Ревизия</div><div class="stat-value">{selected.applied_revision}<span> / {selected.desired_revision}</span></div><div class="stat-foot">Применено / Требуется</div></section><section class="stat"><div class="stat-label"><Users size={17}/>Аккаунты</div><div class="stat-value" title={exactCount(selected.online?selected.status?.users:null)}>{compactCount(selected.online?selected.status?.users:null)}</div><div class="stat-foot">Соединения: <span title={exactCount(selected.online?selected.status?.flows:null)}>{compactCount(selected.online?selected.status?.flows:null)}</span></div></section><section class="stat"><div class="stat-label"><Gauge size={17}/>Загрузка</div><div class="stat-value rate-stat">{selected.online?num(speed(selected.status,'load_down_pct'),1):'—'}<small>Мбит/с</small></div><div class="meter"><i style:width={percent(selected.online?selected.status?.load_down_pct:0)+'%'}></i></div></section><section class="stat"><div class="stat-label"><Gauge size={17}/>Отдача</div><div class="stat-value rate-stat">{selected.online?num(speed(selected.status,'load_up_pct'),1):'—'}<small>Мбит/с</small></div><div class="meter upload"><i style:width={percent(selected.online?selected.status?.load_up_pct:0)+'%'}></i></div></section></div>
     <nav class="agent-tabs" aria-label="Разделы агента">{#each [['overview','Обзор'],['profiles','Профили агента'],['accounts','Аккаунты'],['connection','Подключение'],['diagnostics','Диагностика']] as t}<a href={`/agents/${selectedId}/${t[0]}`} class:active={nodeTab===t[0]} on:click={e=>{if(e.button===0&&!e.metaKey&&!e.ctrlKey&&!e.shiftKey&&!e.altKey){e.preventDefault();tab(t[0])}}}>{t[1]}</a>{/each}</nav>
     {#if nodeTab==='overview'}
      {#if selected.status?.dry_run}<div class="alert warn"><CircleAlert size={16}/>Режим проверки: ограничения не устанавливаются.</div>{/if}
      <div class="node-health"><AgentCard node={selected} condition={status(selected)} compact={true}/></div>
      <div class="page-heading compact-heading"><h2>Графики</h2><Select variant="filter-select" label="Период" value={historyMinutes} options={HISTORY_OPTIONS} onChange={changeHistoryPeriod}/></div>
      <div class="history-grid"><HistoryChart title="Управляемый трафик" unit="Мбит/с" rows={historyRows} minutes={historyMinutes} endAt={historyEnd} step={historyStep} series={[{key:'down',label:'Загрузка',color:'var(--chart-down)'},{key:'up',label:'Отдача',color:'var(--chart-secondary)'}]}/><HistoryChart title="ЦП хоста" unit="%" rows={historyRows} minutes={historyMinutes} endAt={historyEnd} step={historyStep} ceiling={100} series={[{key:'cpu',label:'ЦП',color:'var(--chart-cpu)'}]}/><HistoryChart title="Память хоста" unit="МиБ" rows={historyRows} minutes={historyMinutes} endAt={historyEnd} step={historyStep} ceiling={(selected.status?.host_ram_total||0)/1048576} series={[{key:'ram',label:'RAM',color:'var(--chart-memory)'}]}/><HistoryChart title="Активность" unit="" compactCounts={true} rows={historyRows} minutes={historyMinutes} endAt={historyEnd} step={historyStep} series={[{key:'users',label:'Классы',color:'var(--chart-primary)'},{key:'flows',label:'Соединения',color:'var(--chart-secondary)'}]}/></div>
     {:else if nodeTab==='profiles'}
      <section class="panel"><div class="panel-heading"><h2>Настройки агента</h2></div><div class="form-grid padded"><label class="field"><span class="field-label">Название</span><input bind:value={nodeDraft.name}/></label><div class="field"><span class="field-label">Набор настроек</span><Select label="Набор настроек" value={nodeDraft.setting_id} options={state.settings.map(s=>[s.id,s.name])} onChange={v=>nodeDraft.setting_id=v}/></div><label class="field agent-webhook-field"><span class="field-label">Webhook token</span><input bind:value={nodeDraft.webhook_token} placeholder="Общий токен" autocomplete="off" spellcheck="false" maxlength="256"/></label></div></section>
      <section class="panel"><div class="panel-heading"><h2>Профили агента</h2><span class="count">{nodeDraft.profiles.length}</span><div class="grow"></div><button class="secondary small" on:click={addProfile}><Plus size={16}/>Добавить вход</button></div>
       {#if nodeDraft.profiles.length}<div class="table-wrap"><table class="editable-table"><thead><tr><th>Название</th><th>Inbound Tag</th><th>Профиль Controller</th><th>Макс. / Мин.</th><th></th></tr></thead><tbody>{#each nodeDraft.profiles as p (p.id)}<tr><td><input aria-label="Название профиля агента" placeholder="Профиль" value={p.name} on:input={e=>changeProfile(p.id,'name',e.currentTarget.value)}/></td><td><input class="mono" aria-label="Inbound Tag" placeholder="REALITY" value={p.tag} on:input={e=>changeProfile(p.id,'tag',e.currentTarget.value)}/></td><td><Select label="Профиль Controller" value={p.rule_id||''} options={[['','По умолчанию'],...state.rules.map(r=>[r.id,r.name])]} onChange={v=>changeProfile(p.id,'rule_id',v||null)}/></td><td class="nowrap">{#if effective(p,'mode',nodeDraft.setting_id,state)==='fair_use'}Общий канал{:else}{effective(p,'speed_client',nodeDraft.setting_id,state)} / {effective(p,'speed_client_min',nodeDraft.setting_id,state)} <small>Мбит/с</small>{/if}<div class="muted mini">{modeLabel(effective(p,'mode',nodeDraft.setting_id,state))}</div></td><td><button class="icon-button danger" title="Удалить вход" on:click={()=>removeProfile(p.id)}><Trash2 size={17}/></button></td></tr>{/each}</tbody></table></div>{:else}<div class="empty compact-empty"><Layers3 size={26}/><h3>Нет управляемых входов</h3><button class="secondary" on:click={addProfile}><Plus size={16}/>Добавить вход</button></div>{/if}
      </section>
     {:else if nodeTab==='connection'}
      <section class="panel"><div class="panel-heading"><h2>Регистрация</h2><div class="grow"></div><span class={'agent-state '+(selected.enrolled?'good':'muted')}>{selected.enrolled?'Сертификат выдан':'Ожидание'}</span></div><div class="padded"><div class="kv"><span>Идентификатор</span><code>{selected.id}</code><button class="icon-button" title="Копировать" on:click={()=>copy(selected.id)}><Copy size={16}/></button></div><div class="kv"><span>Последняя связь</span><strong>{when(selected.last_seen)}</strong></div><div class="actions wrap"><button class="secondary" disabled={busy} on:click={reissue}><KeyRound size={16}/>Выпустить токен</button>{#if selected.enabled}<button class="secondary danger" disabled={busy} on:click={revoke}><ShieldOff size={16}/>Отозвать доступ</button>{/if}</div></div></section>
      <section class="panel"><div class="panel-heading"><h2>Docker Compose</h2><div class="grow"></div>{#if connectionConfig?.id===selected.id}<button class="secondary small" on:click={()=>copy(compose(connectionConfig))}><Copy size={15}/>Копировать</button>{/if}</div>{#if connectionConfig?.id===selected.id}{#if !selected.enrolled&&!connectionConfig.registration_active}<div class="inline-note">Для новой регистрации выпустите действующий токен.</div>{/if}<pre>{compose(connectionConfig)}</pre>{:else}<div class="small-empty">Загрузка…</div>{/if}</section>
      <section class="panel"><div class="panel-heading"><h2>Правило Routing</h2><div class="grow"></div><button class="secondary small" on:click={()=>copy(route(selected))}><Copy size={15}/>Копировать</button></div><pre>{route(selected)}</pre></section>
     {:else if nodeTab==='diagnostics'}
      <div class="diagnostic-grid">
       {#each [{title:'Процесс',icon:Activity,rows:[['ЦП процесса',selected.online?num(selected.status?.process_cpu_pct,1)+' %':'—'],['Память процесса',selected.online?num((selected.status?.process_rss_bytes??0)/1048576,1)+' МиБ':'—'],['Время работы',selected.online?num(selected.status?.uptime_seconds)+' с':'—']]},{title:'Сеть',icon:Network,rows:[['Сетевой backend',selected.status?.network_backend],['Классификатор',selected.status?.classifier_backend],['Unix-сокет',selected.status?.unix_socket],['Режим проверки',selected.status?selected.status.dry_run?'Да':'Нет':'—']]},{title:'Очередь',icon:Gauge,rows:[['В очереди',num(selected.status?.queue_depth)],['Потери',num(selected.status?.queue_dropped)],['Классификация',num(selected.status?.classification_ms_avg,2)+' мс']]},{title:'Ошибки',icon:CircleAlert,rows:[['TC',num(selected.status?.tc_errors)],['Сверка правил',num(selected.status?.repair_errors)],['Конфигурация',num(selected.status?.reload_errors)],['Исключения email',num(selected.status?.excluded_emails)]]}] as group}<section class="panel diagnostic-panel"><div class="panel-heading"><svelte:component this={group.icon} size={18}/><h2>{group.title}</h2></div><dl>{#each group.rows as kv}<div><dt>{kv[0]}</dt><dd>{kv[1]??'—'}</dd></div>{/each}</dl></section>{/each}
      </div>
     {/if}
    {:else if page==='node'}<div class="panel empty">Агент не найден<button class="secondary" on:click={()=>go('nodes')}>Агенты</button></div>
    {:else if page==='settings'||page==='rules'}
     <div class="page-heading"><div><div class="eyebrow">Управление</div><h1>{page==='settings'?'Настройки':'Профили'} <span class="heading-count">{state[page].length}</span></h1></div><button class="primary" on:click={()=>edit(page)}><Plus size={18}/>{page==='settings'?'Создать набор':'Создать профиль'}</button></div>
     {#if page==='settings'}<section class="panel"><div class="panel-heading"><KeyRound size={17}/><h2>Общий webhook token</h2></div><div class="padded"><div class="token-line"><input bind:value={webhookToken} aria-label="Общий webhook token" autocomplete="off"/><button class="secondary" on:click={generateToken}>Сгенерировать</button><button class="primary" disabled={busy} on:click={saveWebhook}><Check size={16}/>Сохранить</button></div></div></section>{/if}
     <section class="panel">{#if state[page].length}<div class="table-wrap"><table class="catalog-table"><thead><tr><th>Название</th>{#if page==='settings'}<th>Канал</th><th>Режим</th><th>Агенты</th><th>Исключения</th>{:else}<th>Режим</th><th>Макс. / Мин.</th><th>Параметры</th><th>Назначения</th>{/if}<th></th></tr></thead><tbody use:sortable={orderOptions(page,state[page],busy||sortPending)}>{#each catalogRows as item (item.id)}<tr data-sort-id={item.id}><td><div class="catalog-name"><button class="cell-title" on:click={()=>edit(page,item)}><span class="node-icon">{#if page==='settings'}<Settings2 size={17}/>{:else}<Layers3 size={17}/>{/if}</span>{item.name}</button></div></td>{#if page==='settings'}<td>{num(item.values.max_limit)} <small>Мбит/с</small></td><td>{modeLabel(item.values.mode)}</td><td>{(usage.settings.get(item.id)||0)}</td><td title={exactCount(item.exclusions.length)}>{compactCount(item.exclusions.length)}</td>{:else}<td>{item.values.mode?modeLabel(item.values.mode):'Наследуется'}</td><td>{#if item.values.mode==='fair_use'}Общий канал{:else}{item.values.speed_client??'—'} / {item.values.speed_client_min??'—'}{/if}</td><td>{Object.keys(item.values).length} / {policyFields.length}</td><td title={exactCount(usage.rules.get(item.id)||0)}>{compactCount(usage.rules.get(item.id)||0)}</td>{/if}<td><div class="actions"><button class="icon-button" title="Редактировать" on:click={()=>edit(page,item)}><Pencil size={16}/></button><button class="icon-button danger" title={page==='settings'&&state.settings.length<=1?'Последний набор нельзя удалить':'Удалить'} disabled={busy||(page==='settings'&&state.settings.length<=1)} on:click={()=>del(page,item)}><Trash2 size={16}/></button></div></td></tr>{/each}</tbody></table></div>{:else}<div class="empty"><Layers3 size={30}/><h3>Нет профилей</h3></div>{/if}</section>
    {:else if page==='exclusions'}
     <div class="page-heading"><h1>Исключения</h1><button class="primary" disabled={busy} on:click={()=>run(()=>api('/exclusions','PUT',{emails:exclusionsTags}),'Исключения сохранены')}><Check size={17}/>Сохранить</button></div><section class="panel"><div class="panel-heading"><ShieldCheck size={19}/><h2>Общие email</h2><span class="count" title={exactCount(exclusionsTags.length)}>{compactCount(exclusionsTags.length)}</span></div><div class="padded"><Tags bind:values={exclusionsTags}/></div></section>
    {:else if page==='audit'}
     <div class="page-heading"><div><div class="eyebrow">Управление</div><h1>Журнал</h1></div></div><section class="panel"><div class="table-wrap"><table><thead><tr><th>Время</th><th>Действие</th></tr></thead><tbody>{#each visibleAudit as a}<tr><td class="muted">{when(a.at)}</td><td>{a.action}</td></tr>{:else}<tr><td colspan="2">Нет записей</td></tr>{/each}</tbody></table></div><Pagination page={auditPage} total={audit.length} size={50} onPage={p=>auditPage=p}/></section>
    {:else if page==='user'}
     <UserSettings {api} onUser={v=>{user=v}} notify={v=>notice=v} {copy}/>
    {:else if page==='accounts'}
     <div class="page-heading"><div><div class="eyebrow">Мониторинг</div><h1>Аккаунты</h1></div><div class="field agent-select"><span class="field-label">Агент</span><Select label="Агент" value={accountNode} options={state.nodes.map(n=>[n.id,n.name])} placeholder="Нет агентов" onChange={v=>{accountNode=v;resetAccountView();accountChanged()}}/></div></div>
    {/if}
    {#if page==='accounts'||(page==='node'&&nodeTab==='accounts')}
     <section class="panel"><div class="panel-heading"><div class="search"><Search size={17}/><input bind:value={accountSearch} on:input={accountChanged} placeholder="Email или вход"/></div><div class="grow"></div><Select variant="filter-select" label="Состояние" value={accountFilter} options={[['all','Все состояния'],['Normal','Норма'],['Ramp','Снижение'],['Limited','Ограничен'],['Recovery','Возврат']]} onChange={v=>{accountFilter=v;accountChanged()}}/><span class="count" title={exactCount(telemetry.users?.matched??accountRows.length)+' / '+exactCount(telemetry.users?.total||0)}>{compactCount(telemetry.users?.matched??accountRows.length)} / {compactCount(telemetry.users?.total||0)}</span>{#if telemetry.has_snapshot&&(telemetry.stale||accountError||telemetry.offline)}<span class="account-stale-dot" role="img" aria-label="Показаны последние полученные данные" title={telemetry.offline?'Агент не в сети. Показаны последние полученные данные':'Показаны последние полученные данные'}></span>{/if}</div>
      {#if telemetry.users?.truncated}<div class="inline-note">Первые 4096 аккаунтов</div>{/if}
      {#if telemetry.has_snapshot&&!telemetry.stale&&!accountError&&!telemetry.offline&&(telemetry.pending||(accountLoading&&snapshotKey!==lastAccountKey))}<div class="inline-note" role="status">Обновление данных…</div>{/if}

      {#if !telemetry.has_snapshot&&accountError}<div class="empty compact-empty">Не удалось загрузить аккаунты. Повторяем запрос…</div>{:else if accountTarget()&&!telemetry.has_snapshot&&(!accountLoaded||telemetry.pending)}<div class="accounts-loading" role="status" aria-label="Загрузка аккаунтов"><span class="spinner"></span></div>{:else if telemetry.offline&&!telemetry.has_snapshot}<div class="empty compact-empty">Агент не в сети</div>{:else if accountRows.length}<div class="table-wrap"><table><thead><tr><th>Email</th><th>Вход</th><th>Загрузка / Лимит</th><th>Отдача / Лимит</th><th>Класс</th></tr></thead><tbody>{#each accountRows as a (JSON.stringify([a.inbound,a.email]))}<tr><td class="account-email">{a.email}</td><td class="mono">{a.inbound}</td><td><div>{rate(a.down?.measured)} / {rate(a.down?.ceil)} <small>Мбит/с</small></div><span class={'agent-state mini '+shapeColor(a.down?.mode)}>{shapeState(a.down?.mode)}</span></td><td><div>{rate(a.up?.measured)} / {rate(a.up?.ceil)} <small>Мбит/с</small></div><span class={'agent-state mini '+shapeColor(a.up?.mode)}>{shapeState(a.up?.mode)}</span></td><td class="mono muted">{a.class}</td></tr>{/each}</tbody></table></div>{:else}<div class="empty"><Users size={30}/><h3>Нет аккаунтов</h3></div>{/if}<Pagination page={accountPage} total={telemetry.users?.matched??0} size={accountSize} onPage={changeAccountPage} onSize={changeAccountSize}/>
     </section>
    {/if}
   </div>
   {/key}
  </main>
  <nav class="dock" aria-label="Мобильная навигация">{#each [nav[1],nav[2],nav[0],nav[3]] as item}<a href={paths[item.id]} class:home={item.id==='overview'} class:active={page===item.id||(item.id==='nodes'&&page==='node')} aria-label={item.label} title={item.label} aria-current={page===item.id||(item.id==='nodes'&&page==='node')?'page':undefined} on:click={e=>{if(!e.ctrlKey&&!e.metaKey&&!e.shiftKey&&!e.altKey){e.preventDefault();go(item.id)}}}><span class="dock-icon"><svelte:component this={item.icon} size={item.id==='overview'?26:22} strokeWidth={1.7}/></span></a>{/each}<button type="button" class="dock-more-button" class:active={nav.slice(4).some(n=>n.id===page)} aria-label="Ещё" aria-controls="dock-more-menu" aria-expanded={navMore} on:click={()=>navMore=!navMore}><span class="dock-icon"><MoreHorizontal size={23}/></span></button>{#if navMore}<div class="dock-more" id="dock-more-menu" in:fly={{y:6,duration:motion(140)}}>{#each nav.slice(4) as item}<a href={paths[item.id]} class:active={page===item.id} on:click={e=>{e.preventDefault();navMore=false;go(item.id)}}><svelte:component this={item.icon} size={17}/>{item.label}</a>{/each}</div>{/if}</nav>
 </div>
{/if}
{#if editor&&authenticated}
 <div class="modal-backdrop" transition:fade={{duration:motion(150)}} role="presentation" on:click={e=>{if(e.target===e.currentTarget&&!busy)editor=null}}><section class="modal" transition:scale={{start:0.98,duration:motion(180)}} class:wide={editor.kind!=='nodes'} role="dialog" aria-modal="true" aria-label="Редактирование"><div class="modal-header"><div><div class="eyebrow">{editor.kind==='nodes'?'Агенты':editor.kind==='settings'?'Настройки':'Профили'}</div><h2>{editor.id?'Редактирование':'Создание'}</h2></div><button class="icon-button" title="Закрыть" on:click={()=>editor=null} disabled={busy}><X size={21}/></button></div>
  <form on:submit|preventDefault={saveEditor}><div class="modal-body">
   {#if editor.kind==='settings'}<div class="form-grid settings-header"><label class="field"><span class="field-label">Название</span><input bind:value={editor.data.name} required maxlength="80"/></label><Field field={settingHeaderField} value={editor.data.values.dry_run} onChange={v=>fieldChange('dry_run',v)}/></div>
   {:else}<label class="field"><span class="field-label">Название</span><input bind:value={editor.data.name} required maxlength="80"/></label>{/if}
   {#if editor.kind==='nodes'}<div class="field"><span class="field-label">Настройки</span><Select label="Настройки" value={editor.data.setting_id} options={state.settings.map(s=>[s.id,s.name])} onChange={v=>editor.data.setting_id=v}/></div>
   {:else if editor.kind==='settings'}{#each visibleSettingGroups(editor.data.values) as group (group.name)}<div class="form-section"><h3>{group.name}</h3><div class="form-grid settings-grid">{#each group.fields as f (f.key)}<Field field={f} value={editor.data.values[f.key]} onChange={v=>fieldChange(f.key,v)}/>{/each}</div>{#if group.name==='Квота'}{#each quotaWarnings(editor.data.values) as warning}<p class="profile-hint">{warning}</p>{/each}{/if}</div>{/each}<div class="form-section"><h3>Исключения email</h3><Tags bind:values={editor.data.exclusions}/></div>
   {:else}<div class="form-section"><div class="profile-section-heading"><h3>Параметры профиля</h3><span class="count">{activeFields.length} / {policyFields.length}</span></div><p class="profile-hint">Не добавленные параметры наследуются из настроек агента.</p>{#each quotaWarnings(editor.data.values) as warning}<p class="profile-hint">{warning}</p>{/each}<div class="profile-add"><Select label="Добавить параметр" placeholder={availableFields.length?'Выберите параметр':'Все параметры добавлены'} value={profileFieldKey} options={availableFields.map(f=>[f.key,f.label])} onChange={v=>profileFieldKey=v} disabled={busy}/><button type="button" class="secondary" disabled={busy||!profileFieldKey} on:click={addRuleField}><Plus size={16}/>Добавить</button></div>{#if activeFields.length}<div class="profile-fields">{#each activeFields as f (f.key)}<div class="profile-field"><Field field={f} value={editor.data.values[f.key]} disabled={busy} onChange={v=>fieldChange(f.key,v)}/><button type="button" class="icon-button danger" title={'Удалить: '+f.label} aria-label={'Удалить: '+f.label} disabled={busy} on:click={()=>removeRuleField(f.key)}><Trash2 size={17}/></button></div>{/each}</div>{:else}<div class="profile-empty">Нет переопределений. Используются настройки агента.</div>{/if}</div>{/if}
   {#if editorError}<div class="alert bad"><CircleAlert size={17}/>{editorError}</div>{/if}
  </div><div class="modal-footer"><button type="button" class="secondary" disabled={busy} on:click={()=>editor=null}>Отмена</button><button class="primary" type="submit" disabled={busy}><Check size={17}/>{busy?'Сохранение…':'Сохранить'}</button></div></form>
 </section></div>
{/if}
{#if credentials&&authenticated}
 <div class="modal-backdrop" transition:fade={{duration:motion(150)}}><section class="modal wide" transition:scale={{start:0.98,duration:motion(180)}} role="dialog" aria-modal="true" aria-label="Подключение агента"><div class="modal-header"><div><div class="eyebrow">Регистрация · 24 ч</div><h2>Подключение агента</h2></div><button class="icon-button" on:click={()=>credentials=null} title="Закрыть"><X size={21}/></button></div><div class="modal-body"><div class="code-heading"><strong>Docker Compose</strong><button class="secondary small" on:click={()=>copy(compose(credentials))}><Copy size={16}/>Копировать</button></div><pre>{compose(credentials)}</pre><div class="code-heading"><strong>Правило Routing</strong><button class="secondary small" on:click={()=>copy(credentials.routing_rule)}><Copy size={16}/>Копировать</button></div><pre>{credentials.routing_rule}</pre></div><div class="modal-footer"><button class="primary" on:click={()=>{let id=credentials.id;credentials=null;let n=byId(state.nodes,id);if(n)openNode(n)}}>Готово<Check size={17}/></button></div></section></div>
{/if}

{#if authenticated&&toasts.length}<ToastStack items={toasts} onDismiss={dismissToast} onExpanded={v=>toastHover=v}/>{/if}
