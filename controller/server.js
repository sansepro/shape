#!/usr/bin/env node
import http from 'node:http';
import {readFile,writeFile,mkdir,mkdtemp,rm} from 'node:fs/promises';
import {resolve,join,extname} from 'node:path';
import {tmpdir} from 'node:os';
import {fileURLToPath} from 'node:url';
import {randomBytes,randomUUID,X509Certificate} from 'node:crypto';
import {execFile} from 'node:child_process';
import {promisify} from 'node:util';
import grpc from '@grpc/grpc-js';
import loader from '@grpc/proto-loader';
import {openStore} from './store.js';
import {archivedView} from './history.js';
import {historyPeriod,DAY_MS} from '../shared/history.js';
import {createAdmin,verifyAdmin} from './setup.js';
import {newFactor,activateFactor,verifyFactor,changeUsername,changePassword,userView} from './security.js';
import {Challenges} from './challenges.js';
import {initializeCA} from './pki.js';
import {PROTOCOL,agentAuthenticator} from './agent-auth.js';
import {deployment} from './deployment.js';
import {Problem,createNode,recompute,find,settings,rules,label,emails,nodeProfiles,issue,secret,digest,publicState,publicRuntime,webhookToken,deleteSetting,registrationCandidate,finishRegistration,reorderCatalog} from './model.js';
import {subscription,lease,expire,reset,acceptDelta,summary,accountResponse,inheritAccounts,disconnectAccounts,clearAccounts,pruneAccountCaches,historyView,dirtyHistory,restoreHistory} from './telemetry.js';
import {shouldSend,sent,acknowledge} from './sync.js';
const exec=promisify(execFile), ROOT=fileURLToPath(new URL('../',import.meta.url));
const DATA='/data';
await mkdir(DATA,{recursive:true,mode:0o700});
process.umask(0o077);
const store=openStore(join(DATA,'controller.sqlite3'));
let administrator=store.admin(), setupToken=administrator?null:secret(), setupBusy=false;
const pki=await initializeCA(DATA), {CA,CAKEY,ca}=pki;
let {state}=store.loadState();
const live=new Map();for(const row of store.statuses()){if(state.nodes.some(n=>n.id===row.node_id))live.set(row.node_id,{applied:Number(row.applied),error:row.error,last:row.last_seen||0});}
store.saveHistory([],Date.now()-DAY_MS);
for(const n of state.nodes){const l=live.get(n.id)||{applied:0,last:0};for(const row of store.history(n.id,Date.now()-86400000))restoreHistory(l,row);live.set(n.id,l);}
function flushHistory(){try{const rows=[];for(const [id,l] of live)rows.push(...dirtyHistory(id,l));store.saveHistory(rows,Date.now()-86400000);for(const l of live.values())l.dirtyMinutes?.clear();}catch{console.error('history persistence failed')}}
const historyTimer=setInterval(flushHistory,60000);historyTimer.unref();
let mutation=Promise.resolve(), generation=randomUUID(), runtimeVersion=0;
function mutate(action,fn){const run=mutation.then(async()=>{const next=structuredClone(state);const result=await fn(next);recompute(next);store.save(next,action);state=next;generation=randomUUID();runtimeVersion++;broadcast();return result});mutation=run.catch(()=>{});return run}
const error=(message,status)=>{throw new Problem(message,status)};
const send=(call,message)=>{try{if(!call.destroyed){if(call.writableLength>=8)call.destroy(new Error('slow control stream'));else call.write(message)}}catch{call.destroy()}};
function control(l,fields={}){if(l?.ready&&l.call&&!l.call.destroyed)send(l.call,{protocol_version:PROTOCOL,subscription:String(subscription(l)),...fields})}
function sendConfig(n,l,force=false){if(!l?.call||l.call.destroyed||!shouldSend(l,n.desired.revision,Date.now(),force))return;sent(l,n.desired.revision);control(l,{revision:String(n.desired.revision),configuration_json:Buffer.from(JSON.stringify(n.desired))})}
function broadcast(){for(const [id,l] of live){const n=state.nodes.find(n=>n.id===id);if(!n){l.call?.destroy();live.delete(id);continue}if(!n.enabled||l.fingerprint!==n.fingerprint){l.call?.destroy();l.call=null;clearAccounts(l);continue}sendConfig(n,l)}}
const pendingTelemetry=new Map();
function queueTelemetry(id,l,msg){if(!msg.summary&&!msg.inbounds)return;const old=pendingTelemetry.get(id);pendingTelemetry.set(id,{l,msg:{summary:msg.summary||((old?.l===l)?old.msg.summary:null),inbounds:msg.inbounds||((old?.l===l)?old.msg.inbounds:null)}});}
function flushTelemetry(){for(const [id,v] of pendingTelemetry){if(live.get(id)!==v.l||!v.l.call)continue;try{summary(v.l,v.msg);runtimeVersion++;}catch{v.l.call.destroy()}}pendingTelemetry.clear()}
const telemetryTimer=setInterval(flushTelemetry,250);telemetryTimer.unref();
function persistStatus(id,l){try{store.status(id,l)}catch{console.error('status persistence failed')}}
async function certificate(n,csr){const d=await mkdtemp(join(tmpdir(),'shape-csr-'));try{const input=join(d,'request.pem'),output=join(d,'cert.pem'),ext=join(d,'extensions');await writeFile(input,csr,{mode:0o600});await writeFile(ext,'basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=clientAuth\nsubjectKeyIdentifier=hash\nauthorityKeyIdentifier=keyid,issuer\n');await exec('openssl',['req','-in',input,'-verify','-noout'],{timeout:5000,maxBuffer:65536});await exec('openssl',['x509','-req','-in',input,'-CA',CA,'-CAkey',CAKEY,'-set_serial','0x'+randomBytes(16).toString('hex'),'-subj',`/CN=${n.id}`,'-days','365','-sha256','-extfile',ext,'-out',output],{timeout:5000,maxBuffer:65536});const pem=await readFile(output,'utf8');const x=new X509Certificate(pem);return {pem,fingerprint:x.fingerprint256}}catch{error('Некорректный CSR',400)}finally{await rm(d,{recursive:true,force:true})}}
async function enroll(body){if(typeof body.token!=='string'||!/^[0-9a-f]{64}$/.test(body.token)||typeof body.csr!=='string'||body.csr.length>16384)error('Регистрация отклонена',403);const c=digest(body.csr);return mutate('Регистрация агента',async s=>{const n=registrationCandidate(s,body.token,c);if(!n.certificate){const signed=await certificate(n,body.csr);n.certificate=signed.pem;n.fingerprint=signed.fingerprint;n.csr_hash=c;}return {node_id:n.id,certificate:n.certificate,grpc_url:administrator.publicUrl,grpc_ca:ca.toString('utf8')}})}
const proto=grpc.loadPackageDefinition(loader.loadSync(join(ROOT,'protocol/shape.proto'),{keepCase:true,longs:String,defaults:true})).shape.v1;
const grpcServer=new grpc.Server({'grpc.max_receive_message_length':8*1024*1024,'grpc.max_send_message_length':2*1024*1024,'grpc.max_concurrent_streams':4,'grpc.keepalive_time_ms':30000,'grpc.keepalive_timeout_ms':10000,'grpc.max_connection_idle_ms':60000,'grpc.max_connection_age_ms':3600000});
grpcServer.addService(proto.Control.service,{connect:agentAuthenticator({findNode:id=>state.nodes.find(n=>n.id===id),attach:attachAgent,send,deny:call=>call.destroy(Object.assign(new Error('agent not authorized'),{code:grpc.status.PERMISSION_DENIED}))})});
function attachAgent(call,n){
    const fp=n.fingerprint,id=n.id;const prior=live.get(id);prior?.call?.destroy();const l={call,fingerprint:fp,last:Date.now(),sent:0,applied:prior?.applied||0,error:prior?.error||null,telemetry:null,history:prior?.history||[],minuteHistory:prior?.minuteHistory,dirtyMinutes:prior?.dirtyMinutes,ready:false,subscription:0,leaseUntil:0,sequence:0,accounts:new Map()};if(prior?.fingerprint===fp)inheritAccounts(l,prior);live.set(id,l);
    if(n.registration_hash)mutate('Подтверждение регистрации',s=>{const a=s.nodes.find(x=>x.id===id&&x.fingerprint===fp);if(a)finishRegistration(a)}).catch(()=>console.error('registration finalization failed'));
    const end=()=>{if(live.get(id)===l&&l.call){l.call=null;runtimeVersion++;disconnectAccounts(l);persistStatus(id,l)}};call.on('end',()=>{call.end();end()});call.on('close',end);call.on('cancelled',end);
    call.on('data',msg=>{if(live.get(id)!==l||!l.call)return;const current=state.nodes.find(n=>n.id===id&&n.enabled&&n.fingerprint===fp);if(!current||msg.protocol_version!==PROTOCOL){call.destroy();return}const first=!l.ready;l.ready=true;l.last=Date.now();const prev=l.applied;acknowledge(l,msg,current.desired.revision);if(prev!==l.applied||Number(msg.result_revision))persistStatus(id,l);try{queueTelemetry(id,l,msg);if(msg.accounts&&!acceptDelta(l,msg.accounts)){reset(l);control(l)}}catch{call.destroy();return}runtimeVersion++;if(first)control(l);sendConfig(current,l,first);});
    send(call,{protocol_version:PROTOCOL,authenticated:true});
}
// h2c on the private proxy network only. Agent proof is independent of proxy headers.
async function startGrpc(){await new Promise((ok,no)=>grpcServer.bindAsync('0.0.0.0:9443',grpc.ServerCredentials.createInsecure(),(e,p)=>e?no(e):ok(p)));}
if(administrator)await startGrpc(administrator);
const heartbeat=setInterval(()=>{for(const [id,l] of live){if(!l.call)continue;if(Date.now()-l.last>210000){l.call.destroy();continue}const n=state.nodes.find(n=>n.id===id);if(n)sendConfig(n,l);expire(l);control(l);}},10000);heartbeat.unref();
const leases=setInterval(()=>{for(const l of live.values())if(expire(l)){runtimeVersion++;control(l)}pruneAccountCaches(live,Date.now(),l=>{runtimeVersion++;control(l)})},1000);leases.unref();
const sessions=new Map(),limits=new Map(),pendingFactors=new Challenges(),loginChallenges=new Challenges({ttl:180000});let authJobs=0;
function limit(key,max,period){const now=Date.now();let v=limits.get(key);if(!v||v.until<=now)v={n:0,until:now+period};if(++v.n>max)error('Слишком много запросов',429);if(limits.size>10000&&!limits.has(key))error('Слишком много запросов',429);limits.set(key,v)}
setInterval(()=>{const now=Date.now();for(const [k,v] of sessions)if(v<now)sessions.delete(k);for(const [k,v] of limits)if(v.until<now)limits.delete(k);pendingFactors.prune(now,v=>(sessions.get(v.session)||0)>now);loginChallenges.prune(now)},60000).unref();
const headers={'Cache-Control':'no-store','X-Content-Type-Options':'nosniff','Referrer-Policy':'no-referrer','X-Frame-Options':'DENY','Strict-Transport-Security':'max-age=31536000','Content-Security-Policy':"default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; font-src 'self'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'"};
function json(res,status,data,extra={}){res.writeHead(status,{...headers,'Content-Type':'application/json; charset=utf-8',...extra});res.end(JSON.stringify(data))}
const cookie=req=>req.headers.cookie?.split(';').map(x=>x.trim()).find(x=>x.startsWith('__Host-shape='))?.slice(13)||'';
function authorized(req){const t=cookie(req);if(!/^[0-9a-f]{64}$/.test(t))return false;const expires=sessions.get(digest(t));return !!expires&&expires>Date.now()}
const eventClients=new Set();let eventVersion=-1,eventGeneration='',eventPayload='',lastEventBuild=0;
function sendEvents(){const now=Date.now();if(!eventClients.size)return;const changed=runtimeVersion!==eventVersion||generation!==eventGeneration||now-lastEventBuild>=10000;if(changed){eventVersion=runtimeVersion;eventGeneration=generation;lastEventBuild=now;eventPayload=JSON.stringify({generation,runtime:true,nodes:state.nodes.map(n=>publicRuntime(n,live))});}
 for(const client of eventClients){const {req,res}=client;if(!authorized(req)){res.destroy();eventClients.delete(client);continue}if(client.blocked){if(now-client.blocked>10000){res.destroy();eventClients.delete(client)}continue}let text='';if(changed||client.version!==eventVersion||client.generation!==eventGeneration){client.version=eventVersion;client.generation=eventGeneration;text=`event: runtime\ndata: ${eventPayload}\n\n`}else if(now-client.lastPing>=10000){text=': ping\n\n'}if(text){client.lastPing=now;if(!res.write(text)){client.blocked=now;res.once('drain',()=>client.blocked=0)}}}
}
const eventTimer=setInterval(sendEvents,2000);eventTimer.unref();
function openEvents(req,res){const key=digest(cookie(req));if(eventClients.size>=64||[...eventClients].filter(c=>c.key===key).length>=4)error('Лимит потоков',429);res.writeHead(200,{...headers,'Content-Type':'text/event-stream; charset=utf-8','X-Accel-Buffering':'no','Cache-Control':'no-cache, no-store','Connection':'keep-alive'});res.flushHeaders();req.socket.setTimeout(0);const client={req,res,key,version:-1,generation:'',lastPing:Date.now()};eventClients.add(client);res.on('close',()=>eventClients.delete(client));res.write('retry: 3000\n\n');sendEvents();}
function loginSession(res,extra={}){if(sessions.size>=1024)error('Лимит сессий',503);const token=secret();sessions.set(digest(token),Date.now()+8*3600000);return json(res,200,{user:administrator.username,...extra},{'Set-Cookie':`__Host-shape=${token}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=28800`})}
// Snapshot check prevents concurrent logins/security mutations from restoring stale credentials.
async function checkedPassword(config,username,password){if(authJobs>=4)error('Повторите попытку',429);authJobs++;try{return await verifyAdmin(config,username,password)}finally{authJobs--}}
function commitAdmin(previous,next,action=null){if(administrator!==previous)error('Повторите запрос',409);store.updateAdmin(next,action);administrator=next;}
function rotateSession(res,extra={}){sessions.clear();pendingFactors.clear();loginChallenges.clear();return loginSession(res,extra)}
async function userAction(req,res,path,ip){
 if(path==='/api/user'&&req.method==='GET')return json(res,200,userView(administrator));
 if(req.method!=='POST'||!['/api/user/username','/api/user/password','/api/user/totp/start','/api/user/totp/confirm','/api/user/totp/cancel','/api/user/totp/disable'].includes(path))error('Маршрут не найден',404);
 limit(`security:${ip}`,12,60000);limit('security:global',30,60000);
 const b=await body(req,8192),previous=administrator,key=digest(cookie(req));
 if(!authorized(req))error('Требуется авторизация',401);
 if(path.endsWith('/cancel')){pendingFactors.remove(b.challenge,v=>v.session===key);return json(res,200,{ok:true})}
 // The first step already verified the password. Confirmation is bound to
 // that authenticated session and its short-lived, single-use enrollment.
 if(path.endsWith('/confirm')){if(previous.totp)error('2FA уже включена',409);const pending=pendingFactors.attempt(b.challenge,v=>v.session===key);const {factor,recovery}=activateFactor(pending.secret,b.code);commitAdmin(previous,{...previous,totp:factor},'Включение 2FA');return rotateSession(res,{...userView(administrator),recovery_codes:recovery})}
 if(!await checkedPassword(previous,previous.username,b.current_password))error('Неверный пароль',403);
 if(administrator!==previous||!authorized(req))error('Повторите запрос',409);
 if(path.endsWith('/start')){if(previous.totp)error('2FA уже включена',409);const factor=newFactor(previous.username);pendingFactors.removeWhere(v=>v.session===key);const challenge=pendingFactors.issue({session:key,secret:factor.secret});return json(res,200,{...factor,challenge,expires_in:300})}
 let next=verifyFactor(previous,b.code),action;
 if(path.endsWith('/username')){next=changeUsername(next,b.username);action='Изменение логина'}
 else if(path.endsWith('/password')){next=await changePassword(next,b.password);action='Изменение пароля'}
 else {if(!next.totp)error('2FA не включена',409);next={...next};delete next.totp;action='Отключение 2FA'}
 if(!authorized(req))error('Требуется авторизация',401);
 commitAdmin(previous,next,action);return rotateSession(res);
}
function csrf(req){if(!administrator||req.headers.origin!==administrator.publicUrl)error('Недопустимый Origin',403)}
async function body(req,max=1024*1024){if(!/^application\/json(?:;|$)/i.test(req.headers['content-type']||''))error('Требуется JSON',415);const chunks=[];let size=0;for await(const b of req){size+=b.length;if(size>max){req.destroy();error('Запрос слишком большой',413)}chunks.push(b)}try{const v=JSON.parse(Buffer.concat(chunks).toString());if(!v||typeof v!=='object'||Array.isArray(v))throw Error();return v}catch{error('Некорректный JSON',400)}}
function itemId(path,kind){const m=path.match(new RegExp(`^/api/${kind}/([0-9a-f-]{36})(?:/([a-z]+))?$`));return m?{id:m[1],action:m[2]}:null}
async function api(req,res,path,params){const method=req.method;const ip=req.socket.remoteAddress||'unknown';
    if(path==='/api/setup'&&method==='GET')return json(res,200,{required:!administrator});
    if(path==='/api/setup'&&method==='POST'){
        if(administrator||setupBusy)error('Установка недоступна',409);
        limit('setup:global',12,60000);setupBusy=true;
        try{const config=await createAdmin(await body(req,8192),req.headers.origin,setupToken);
            await startGrpc(config);
            try{store.setup(config)}catch(e){grpcServer.forceShutdown();console.error('setup persistence failed');setImmediate(()=>process.exit(1));throw e}
            administrator=config;setupToken=null;return loginSession(res);
        }finally{setupBusy=false}
    }
    if(!administrator)error('Требуется первичная настройка',503);
    if(path==='/api/enroll'&&method==='POST'){limit(`enroll:${ip}`,20,60000);limit('enroll:global',100,60000);return json(res,200,await enroll(await body(req,32768)))}
    if(path==='/api/login'&&method==='POST'){
        csrf(req);limit(`login:${ip}`,8,60000);limit('login:global',50,60000);
        const b=await body(req,8192),previous=administrator;
        if(!await checkedPassword(previous,b.username,b.password))error('Неверный логин или пароль',401);
        if(administrator!==previous)error('Повторите вход',409);
        if(previous.totp){const challenge=loginChallenges.issue({username:previous.username});return json(res,200,{requires_totp:true,challenge,expires_in:180})}
        return loginSession(res)
    }
    if(path==='/api/login/totp'&&method==='POST'){
        csrf(req);limit(`factor:${ip}`,20,60000);limit('factor:global',100,60000);
        const b=await body(req,8192),previous=administrator;
        loginChallenges.attempt(b.challenge,v=>!!previous.totp&&v.username===previous.username);
        const next=verifyFactor(previous,b.code);
        // No await between consuming the factor and issuing the session.
        commitAdmin(previous,next);loginChallenges.remove(b.challenge);return loginSession(res)
    }
    if(path==='/api/login/cancel'&&method==='POST'){csrf(req);limit(`cancel:${ip}`,30,60000);const b=await body(req,8192);loginChallenges.remove(b.challenge);return json(res,200,{ok:true})}
    if(!authorized(req))error('Требуется авторизация',401);
    if(method!=='GET')csrf(req);
    if(path==='/api/user'||path.startsWith('/api/user/'))return userAction(req,res,path,ip);
    if(path==='/api/session'&&method==='GET')return json(res,200,{user:administrator.username});
    if(path==='/api/logout'&&method==='POST'){pendingFactors.removeWhere(v=>v.session===digest(cookie(req)));sessions.delete(digest(cookie(req)));return json(res,200,{ok:true},{'Set-Cookie':'__Host-shape=; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=0'})}
    if(path==='/api/events'&&method==='GET')return openEvents(req,res);
    if(path==='/api/state'&&method==='GET'){
        if(params.get('generation')===generation)return json(res,200,{generation,runtime:true,nodes:state.nodes.map(n=>publicRuntime(n,live))});return json(res,200,{...publicState(state,live),generation});}
    if(path==='/api/audit'&&method==='GET')return json(res,200,store.audit());
    if(path==='/api/order'&&method==='PUT'){const b=await body(req,131072);const names={nodes:'агентов',settings:'настроек',rules:'профилей'};if(typeof b.kind!=='string'||!Object.hasOwn(names,b.kind))error('Неизвестный каталог',400);const order=await mutate('Сортировка '+names[b.kind],s=>reorderCatalog(s,b.kind,b.base,b.order));return json(res,200,{order});}
    if(path==='/api/webhook'&&method==='PUT'){const b=await body(req);await mutate('Общий webhook token',s=>{s.webhook_default_token=webhookToken(b.token)});return json(res,200,{ok:true})}
    if(path==='/api/exclusions'&&method==='PUT'){const b=await body(req);await mutate('Общие исключения',s=>{s.exclusions=emails(b.emails)});return json(res,200,{ok:true})}
    for(const kind of ['settings','rules']){const id=itemId(path,kind);if(path===`/api/${kind}`&&method==='POST'){const b=await body(req);const newId=randomUUID();await mutate(kind==='settings'?'Создание настроек':'Создание правил',s=>{if(s[kind].length>=1000)error('Лимит объектов',400);const v={id:newId,name:label(b.name),values:kind==='settings'?settings(b.values):rules(b.values)};if(kind==='settings')v.exclusions=emails(b.exclusions||[]);s[kind].push(v)});return json(res,201,{id:newId})}if(id&&!id.action&&method==='PUT'){const b=await body(req);await mutate(kind==='settings'?'Изменение настроек':'Изменение правил',s=>{const v=find(s[kind],id.id);v.name=label(b.name);v.values=kind==='settings'?settings(b.values):rules(b.values);if(kind==='settings')v.exclusions=emails(b.exclusions||[])});return json(res,200,{ok:true})}if(id&&!id.action&&method==='DELETE'){await mutate(kind==='settings'?'Удаление настроек':'Удаление правил',s=>{find(s[kind],id.id);if(kind==='settings'){deleteSetting(s,id.id);return;}if(kind==='rules'&&s.nodes.some(n=>n.profiles.some(p=>p.rule_id===id.id)))error('Правила используются',409);s[kind]=s[kind].filter(v=>v.id!==id.id)});return json(res,200,{ok:true})}}
    if(path==='/api/nodes'&&method==='POST'){const b=await body(req);const v=await mutate('Создание агента',s=>createNode(s,b));return json(res,201,deployment(find(state.nodes,v.id),v.token,administrator.publicUrl))}
    const i=itemId(path,'nodes');if(i){const n=find(state.nodes,i.id);if(i.action==='telemetry'&&method==='GET'){const l=live.get(i.id);if(!n.enabled||!n.fingerprint||!l||l.fingerprint!==n.fingerprint)return json(res,200,accountResponse({},params));const online=!!l.ready&&!!l.call&&!l.call.destroyed&&Date.now()-l.last<30000;if(lease(l)){runtimeVersion++;control(l)}return json(res,200,accountResponse(l,params,Date.now(),online))}
        if(i.action==='history'&&method==='GET'){const l=live.get(i.id);if(!params.has('minutes'))return json(res,200,l?.history||[]);const [minutes]=historyPeriod(Number(params.get('minutes')));return json(res,200,minutes>=1440?archivedView(store,i.id,dirtyHistory(i.id,l||{}),minutes):historyView(l,minutes))}
        if(i.action==='deployment'&&method==='GET')return json(res,200,{...deployment(n,null,administrator.publicUrl),registered:!!n.fingerprint});
        if(i.action==='retry'&&method==='POST'){sendConfig(n,live.get(n.id),true);return json(res,200,{ok:true})}
        if(i.action==='reissue'&&method==='POST'){const token=await mutate('Перевыпуск регистрации',s=>issue(find(s.nodes,i.id)));return json(res,200,deployment(find(state.nodes,i.id),token,administrator.publicUrl))}
        if(i.action==='revoke'&&method==='POST'){await mutate('Отзыв доступа агента',s=>{const a=find(s.nodes,i.id);a.enabled=false;finishRegistration(a)});return json(res,200,{ok:true})}
        if(!i.action&&method==='PUT'){const b=await body(req);await mutate('Изменение агента',s=>{const a=find(s.nodes,i.id);a.name=label(b.name);a.setting_id=find(s.settings,b.setting_id).id;a.profiles=nodeProfiles(s,b.profiles);if(Object.hasOwn(b,'webhook_token'))a.webhook_token=webhookToken(b.webhook_token,true)});return json(res,200,{ok:true})}
        if(!i.action&&method==='DELETE'){await mutate('Удаление агента',s=>{s.nodes=s.nodes.filter(n=>n.id!==i.id)});store.deleteStatus(i.id);return json(res,200,{ok:true})}}
    error('Маршрут не найден',404)
}
const dist=join(ROOT,'web/dist');const mime={'.html':'text/html; charset=utf-8','.js':'text/javascript; charset=utf-8','.css':'text/css; charset=utf-8','.woff2':'font/woff2','.woff':'font/woff','.svg':'image/svg+xml','.png':'image/png'};
const server=http.createServer({requestTimeout:15000,headersTimeout:5000,keepAliveTimeout:5000,connectionsCheckingInterval:1000,maxHeaderSize:16384},async(req,res)=>{try{const url=new URL(req.url,'https://localhost'),path=url.pathname;if(path.startsWith('/api/'))return await api(req,res,path,url.searchParams);if(req.method!=='GET'&&req.method!=='HEAD')error('Метод не поддерживается',405);const pageRoute=/^\/(?:overview|agents(?:\/[0-9a-f-]{36}(?:\/(?:overview|profiles|accounts|connection|diagnostics))?)?|accounts|settings|rules|exclusions|audit|user)?\/?$/;const target=pageRoute.test(path)?join(dist,'index.html'):path.startsWith('/assets/')?resolve(dist,'.'+path):null;if(!target||!target.startsWith(dist+'/'))error('Не найдено',404);let data;try{data=await readFile(target)}catch{error('Не найдено',404)}res.writeHead(200,{...headers,'Content-Type':mime[extname(target)]||'application/octet-stream',...(path.startsWith('/assets/')?{'Cache-Control':'public, max-age=31536000, immutable'}:{})});res.end(req.method==='HEAD'?undefined:data)}catch(e){if(res.headersSent||res.destroyed)return;if(!(e instanceof Problem))console.error('request failed',e.code||e.name);json(res,e instanceof Problem?e.status:500,{error:e instanceof Problem?e.message:'Внутренняя ошибка'})}});
server.maxConnections=512;server.maxRequestsPerSocket=200;server.setTimeout(20000,s=>s.destroy());server.listen(8080,'0.0.0.0',()=>{console.log('shape-controller ready');if(setupToken)console.log('First setup code: '+setupToken)});
for(const sig of ['SIGTERM','SIGINT'])process.once(sig,()=>{clearInterval(heartbeat);clearInterval(leases);clearInterval(historyTimer);clearInterval(eventTimer);clearInterval(telemetryTimer);flushTelemetry();flushHistory();for(const c of eventClients)c.res.end();grpcServer.forceShutdown();server.close();setTimeout(()=>process.exit(0),3000).unref();});
