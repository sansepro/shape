import {accountMeta} from './telemetry.js';
import {randomUUID,randomBytes,createHash} from 'node:crypto';
import {defaults,settingFields,policyFields} from '../shared/schema.js';
export class Problem extends Error {constructor(message,status=400){super(message);this.status=status;}}
const fail=(s,status)=>{throw new Problem(s,status)};
const obj=(x)=>x!==null&&typeof x==='object'&&!Array.isArray(x);
const own=(x,k)=>Object.hasOwn(x,k);
const bytes=x=>Buffer.byteLength(x,'utf8');
const invalid=s=>/[\x00-\x1f\x7f-\x9f]/u.test(s);
export const secret=()=>randomBytes(32).toString('hex');
export const digest=s=>createHash('sha256').update(s).digest('hex');
export function label(v,max=80){if(typeof v!=='string'||!v.trim()||bytes(v.trim())>max||invalid(v))fail('Некорректное название');return v.trim()}
export function tag(v){if(typeof v!=='string'||!v||v.trim()!==v||bytes(v)>128||invalid(v))fail('Некорректный Inbound Tag');return v}
export function emails(v){if(!Array.isArray(v)||v.length>10000)fail('Некорректный список email');let out=[];for(let s of v){if(typeof s!=='string'||!s||s.trim()!==s||bytes(s)>256||invalid(s))fail('Некорректный email');out.push(s)}return [...new Set(out)].sort()}
function fields(input,schema,partial=false){if(!obj(input))fail('Некорректные параметры');let out={};for(const k of Object.keys(input))if(!schema.some(f=>f.key===k))fail(`Неизвестный параметр: ${k}`);for(const f of schema){if(partial&&!own(input,f.key))continue;const v=own(input,f.key)?input[f.key]:f.value;if(f.type==='number'&&(typeof v!=='number'||!Number.isFinite(v)||v<f.min||v>f.max||(f.step===1&&!Number.isSafeInteger(v))))fail(`Некорректное значение: ${f.key}`);if(f.type==='select'&&!f.options.some(([k])=>k===v))fail(`Некорректное значение: ${f.key}`);if(f.type==='boolean'&&typeof v!=='boolean')fail(`Некорректное значение: ${f.key}`);if(f.type==='text'&&(typeof v!=='string'||!v||invalid(v)))fail(`Некорректное значение: ${f.key}`);out[f.key]=v}return out}
function validatePolicy(p,max){if((p.mode!=='fair_use'&&(p.speed_client_min>p.speed_client||p.speed_client>max))||p.idle_pct>=p.threshold)fail('Некорректный диапазон скорости или порогов')}
export function settings(input){const v=fields(input,settingFields);validatePolicy(v,v.max_limit);if(v.interface!=='auto'&&!v.interface.split(',').every(s=>/^[a-zA-Z0-9_.:-]{1,15}$/.test(s.trim())))fail('Некорректный интерфейс');if(!/^@[a-zA-Z0-9_.-]{1,107}$/.test(v.unix_socket))fail('Некорректный Unix-сокет');if(v.network_backend==='tc'&&v.classifier_backend==='ebpf')fail('eBPF требует RTNETLINK');return v}
export function rules(input){const v=fields(input,policyFields,true);if(v.mode!=='fair_use'&&own(v,'speed_client')&&own(v,'speed_client_min')&&v.speed_client_min>v.speed_client)fail('Минимум выше максимума');if(own(v,'threshold')&&own(v,'idle_pct')&&v.idle_pct>=v.threshold)fail('Порог простоя выше порога нагрузки');return v}
export function find(list,id){const v=list.find(x=>x.id===id);if(!v)fail('Объект не найден',404);return v}
const defaultSettings=()=>({id:randomUUID(),name:'Стандартные',values:{...defaults},exclusions:[]});
export function initial(){return {schema:1,settings:[defaultSettings()],rules:[],nodes:[],exclusions:[],webhook_default_token:secret()}}
const sorted=v=>Array.isArray(v)?v.map(sorted):obj(v)?Object.fromEntries(Object.keys(v).sort().map(k=>[k,sorted(v[k])])):v;
const stable=v=>JSON.stringify(sorted(v));
export function webhookToken(v,allowEmpty=false){if(allowEmpty&&(v===''||v===null))return '';if(typeof v!=='string'||v.length<24||v.length>256||v.startsWith('REPLACE_')||!/^[!-~]+$/.test(v))fail('Токен: 24–256 печатных ASCII-символов без пробелов');return v}
// Only persisted configuration is projected onto the current schema. API
// requests still use strict fields(), and known values are never coerced.
function storedFields(values,schema,removed,kind){
  if(!obj(values))fail('Некорректные параметры');
  const allowed=new Set(schema.map(f=>f.key));
  const entries=Object.entries(values);
  for(const [key] of entries)if(!allowed.has(key))removed.add(`${kind}.${key}`);
  return Object.fromEntries(entries.filter(([key])=>allowed.has(key)));
}
// Existing per-node tokens remain overrides; migration must not invalidate Xray.
export function ensureSettings(state,removed=null){
  let changed=false;
  if(!Array.isArray(state.settings)||!state.settings.length){state.settings=[defaultSettings()];changed=true}
  for(const n of state.nodes){
    if(state.settings.some(s=>s.id===n.setting_id))continue;
    n.setting_id=state.settings[0].id;changed=true;
    try{effective(state,n)}catch(e){
      // Preserve an otherwise incompatible node's last valid policy rather than silently dropping rules.
      if(!(e instanceof Problem)||!n.desired?.settings)throw e;
      const {webhook_token:ignored,...previous}=n.desired.settings;
      const recovered={id:randomUUID(),name:'Восстановленные',values:settings(removed?storedFields(previous,settingFields,removed,'recovered'):previous),exclusions:emails(n.desired.exclusions||[]).filter(v=>!state.exclusions.includes(v))};
      state.settings.push(recovered);n.setting_id=recovered.id;effective(state,n);
    }
  }
  return changed;
}
export function migrate(state,removed=new Set()){
  let changed=false;
  if(state.webhook_default_token===undefined){state.webhook_default_token=secret();changed=true}
  webhookToken(state.webhook_default_token);
  for(const [kind,schema,validate] of [['settings',settingFields,settings],['rules',policyFields,rules]]){
    for(const entry of state[kind]||[]){
      const values=storedFields(entry.values,schema,removed,kind);
      if(Object.keys(values).length!==Object.keys(entry.values).length){
        validate(values);entry.values=values;changed=true;
      }
    }
  }
  return ensureSettings(state,removed)||changed;
}
export function deleteSetting(state,id){find(state.settings,id);if(state.settings.length<=1)fail('Последний набор настроек нельзя удалить',409);if(state.nodes.some(n=>n.setting_id===id))fail('Настройки используются',409);state.settings=state.settings.filter(s=>s.id!==id)}
// Retain the last issued token for authenticated deployment display only. Authentication still uses the hash.
export function registrationView(node,now=Date.now()){
  const token=typeof node.registration_token==='string'&&/^[0-9a-f]{64}$/.test(node.registration_token)?node.registration_token:null;
  const matches=!!token&&digest(token)===node.registration_hash;
  const status=!node.enabled?'revoked':node.fingerprint?'used':!node.registration_hash?'unavailable':node.registration_expires<=now?'expired':matches?'active':'legacy';
  return {token,registration_status:status,registration_active:status==='active',registration_expires:node.registration_expires??null};
}
export function effective(state,node){const s=find(state.settings,node.setting_id);const values={...settings(s.values),webhook_token:webhookToken(node.webhook_token||state.webhook_default_token)};const exclusions=emails([...new Set([...state.exclusions,...s.exclusions])]);const profiles=Object.create(null);if(node.profiles.length>256)fail('Не более 256 входов на агент');for(const p of node.profiles){const t=tag(p.tag);if(own(profiles,t))fail(`Повторяющийся Inbound Tag: ${t}`);const r=p.rule_id?rules(find(state.rules,p.rule_id).values):{};validatePolicy({...values,...r},values.max_limit);profiles[t]=r}const quota=values.mode==='quota'||Object.values(profiles).some(r=>(r.mode??values.mode)==='quota');if(!quota){delete values.quota_window;delete values.quota_penalty}for(const r of Object.values(profiles)){if((r.mode??values.mode)!=='quota'){delete r.quota_window;delete r.quota_penalty}}return {settings:values,profiles,exclusions}}
export function recompute(state){ensureSettings(state);for(const n of state.nodes){const desired=effective(state,n);const old=n.desired;if(!old||stable(desired)!==stable({settings:old.settings,profiles:old.profiles,exclusions:old.exclusions})){const revision=(old?.revision??0)+1;if(!Number.isSafeInteger(revision))fail('Исчерпаны ревизии');n.desired={revision,...desired};if(bytes(JSON.stringify(n.desired))>900000||bytes(JSON.stringify({inbounds:desired.profiles}))>250000)fail('Конфигурация слишком большая')}}}
export function issue(node){const token=secret();node.registration_token=token;node.registration_hash=digest(token);node.registration_expires=Date.now()+86400000;node.certificate=null;node.fingerprint=null;node.csr_hash=null;node.enabled=true;return token}
export function registrationCandidate(state,token,csrHash,now=Date.now()){
  const h=digest(token);const n=state.nodes.find(n=>n.enabled&&n.registration_hash===h&&n.registration_expires>now);
  if(!n)fail('Регистрация отклонена',403);if(n.csr_hash&&n.csr_hash!==csrHash)fail('Токен уже использован',403);return n;
}
export function finishRegistration(node){node.registration_hash=null;node.registration_expires=null;node.csr_hash=null;}
export function createNode(state,body){if(state.nodes.length>=1000)fail('Лимит агентов');const n={id:randomUUID(),name:label(body.name),setting_id:find(state.settings,body.setting_id).id,profiles:[],webhook_token:'',enabled:true};const token=issue(n);state.nodes.push(n);return {id:n.id,token}}
export function nodeProfiles(state,body){if(!Array.isArray(body)||body.length>256)fail('Некорректные профили агента');const used=new Set();const ids=new Set();return body.map(p=>{if(!obj(p))fail('Некорректный профиль');const t=tag(p.tag);if(used.has(t))fail(`Повторяющийся Inbound Tag: ${t}`);used.add(t);const id=typeof p.id==='string'&&/^[0-9a-f-]{36}$/.test(p.id)?p.id:randomUUID();if(ids.has(id))fail('Повторяющийся ID профиля');ids.add(id);return {id,name:label(p.name||t),tag:t,rule_id:p.rule_id?find(state.rules,p.rule_id).id:null}})}
export function publicRuntime(n,live){const l=live.get(n.id);const online=!!l?.ready&&!!l?.call&&!l.call.destroyed&&Date.now()-l.last<30000;return {id:n.id,applied_revision:l?.applied??0,last_seen:l?.last??null,online,accounts_meta:accountMeta(l,Date.now(),online),error:l?.error??null,status:l?.telemetry?.status??null,inbounds:l?.telemetry?.inbounds??{}}}
export function publicState(s,live){return {settings:s.settings,rules:s.rules,exclusions:s.exclusions,webhook_default_token:s.webhook_default_token,nodes:s.nodes.map(n=>({...publicRuntime(n,live),name:n.name,setting_id:n.setting_id,profiles:n.profiles,webhook_token:n.webhook_token,effective_webhook_token:n.desired.settings.webhook_token,enabled:n.enabled,enrolled:!!n.fingerprint,registration_expires:n.registration_expires,desired_revision:n.desired.revision,inbounds:live.get(n.id)?.telemetry?.inbounds??{}}))}}

// A presentation-only change: retain object identity/configuration and reject
// stale or incomplete permutations (including concurrent creation/deletion).
export function reorderCatalog(state,kind,base,order){
 if(!['nodes','settings','rules'].includes(kind))fail('Неизвестный каталог');
 const current=state[kind],ids=current.map(v=>v.id);
 if(!Array.isArray(base)||!Array.isArray(order)||base.length>1000||order.length>1000||base.some(v=>typeof v!=='string')||order.some(v=>typeof v!=='string'))fail('Некорректный порядок');
 if(base.length!==ids.length||base.some((v,i)=>v!==ids[i]))fail('Список изменился. Повторите сортировку.',409);
 const map=new Map(current.map(v=>[v.id,v]));
 if(order.length!==ids.length||new Set(order).size!==ids.length||order.some(v=>!map.has(v)))fail('Некорректный порядок');
 state[kind]=order.map(v=>map.get(v));
 return order.slice();
}
