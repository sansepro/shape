// Account snapshots are independent of subscriptions; idle caches are bounded.
import {randomUUID} from 'node:crypto';
import {HISTORY_PERIODS,historyPeriod} from '../shared/history.js';
import {HISTORY_KEYS,aggregateView} from './history.js';
export {HISTORY_KEYS} from './history.js';
export const LEASE_MS=120000, ACCOUNT_CACHE_MS=900000, ACCOUNT_STALE_MS=12000;
const epoch=randomUUID();let revision=0;
const touch=l=>{l.accountRevision=`${epoch}:${++revision}`};
export const HISTORY_LIMIT=450;
export const HISTORY_MINUTES=HISTORY_PERIODS.map(p=>p[0]);
export const HISTORY_BUCKETS=1440, BUCKET_MS=60000;
function newMinuteRing(w){return {times:new Float64Array(HISTORY_BUCKETS).fill(-1),sums:new Float64Array(HISTORY_BUCKETS*w),counts:new Uint16Array(HISTORY_BUCKETS*w),mins:new Float64Array(HISTORY_BUCKETS*w).fill(NaN),maxs:new Float64Array(HISTORY_BUCKETS*w).fill(NaN)}}
// At most 450 raw samples and 1440 minute averages per node. No synthetic samples.
export function recordHistory(l,row){
  l.history??=[];if(l.history.length&&row.t-l.history.at(-1).t<1500)return;
  l.history.push(row);if(l.history.length>HISTORY_LIMIT)l.history.shift();
  // Ring indexed by absolute minute. Typed arrays bound memory even at 1000 agents.
  const width=HISTORY_KEYS.length;
  l.minuteHistory??=newMinuteRing(width);
  const ring=l.minuteHistory,t=Math.floor(row.t/BUCKET_MS)*BUCKET_MS,i=Math.floor(t/BUCKET_MS)%HISTORY_BUCKETS,offset=i*width;
  if(ring.times[i]!==t){l.dirtyMinutes?.delete(ring.times[i]);ring.times[i]=t;ring.sums.fill(0,offset,offset+width);ring.counts.fill(0,offset,offset+width);ring.mins.fill(NaN,offset,offset+width);ring.maxs.fill(NaN,offset,offset+width)}
  for(let j=0;j<width;j++){const v=row[HISTORY_KEYS[j]];if(Number.isFinite(v)){const k=offset+j;if(!ring.counts[k]){ring.mins[k]=v;ring.maxs[k]=v}else{ring.mins[k]=Math.min(ring.mins[k],v);ring.maxs[k]=Math.max(ring.maxs[k],v)}ring.sums[k]+=v;ring.counts[k]++}}
  (l.dirtyMinutes??=new Set()).add(t);

}
export function historyView(l,minutes=15,now=Date.now()){
  const [period,,step]=historyPeriod(minutes),start=now-period*BUCKET_MS;
  if(period<=15)return {rows:(l?.history||[]).filter(r=>r.t>=start&&r.t<=now),end:now,step};
  const records=[],ring=l?.minuteHistory,w=HISTORY_KEYS.length;
  if(ring){for(let i=0;i<HISTORY_BUCKETS;i++){const t=ring.times[i];if(t<0||t+BUCKET_MS<=start||t>now)continue;const o=i*w;records.push({t,sums:Array.from(ring.sums.subarray(o,o+w)),counts:Array.from(ring.counts.subarray(o,o+w)),mins:Array.from(ring.mins.subarray(o,o+w)),maxs:Array.from(ring.maxs.subarray(o,o+w))})}}
  return aggregateView(records,period,now);
}

export const ACCOUNT_LIMIT=4096;
const key=r=>JSON.stringify([r.inbound,r.email]);
const validText=(v,max)=>typeof v==='string'&&Buffer.byteLength(v)<=max&&!/[\p{Cc}]/u.test(v);
const validKey=r=>r&&validText(r.email,256)&&r.email.length>0&&validText(r.inbound,128)&&r.inbound.length>0;
const uint=v=>v===undefined||(typeof v==='number'||typeof v==='string'&&/^\d+$/.test(v))&&Number.isSafeInteger(Number(v))&&Number(v)>=0;
const metric=v=>v===undefined||typeof v==='number'&&Number.isFinite(v)&&v>=0;
const directionValid=d=>d==null||(typeof d==='object'&&uint(d.ceil)&&(d.mode===undefined||validText(d.mode,32))&&['measured','average','hot'].every(k=>metric(d[k])));
const rowValid=r=>validKey(r)&&(r.class===undefined||validText(r.class,32))&&uint(r.rate_kbit)&&directionValid(r.up)&&directionValid(r.down);
// Check the operation budget before copying the published map. A complete replacement
// can legitimately remove 4096 old rows and insert 4096 new ones in one delta.
function validOperations(d){
 const lists=[d.removed??[],d.upsert??[],d.patches??[]];
 if(lists.some(a=>!Array.isArray(a)||a.length>ACCOUNT_LIMIT)||lists.reduce((n,a)=>n+a.length,0)>2*ACCOUNT_LIMIT)return false;
 if(d.full&&(lists[0].length||lists[2].length))return false;
 const seen=new Set();for(const list of lists)for(const r of list){if(!validKey(r))return false;const k=key(r);if(seen.has(k))return false;seen.add(k)}
 return lists[1].every(rowValid)&&lists[2].every(rowValid)&&uint(d.total);
}
const numbers=(v)=>Object.fromEntries(Object.entries(v||{}).map(([k,x])=>[k,typeof x==='string'&&/^\d+$/.test(x)&&!['email','inbound','tag','class','mode','unix_socket','event_backend','network_backend','classifier_backend'].includes(k)?Number(x):x]));
export function subscription(l,now=Date.now()){return l.leaseUntil>now?l.subscription:0}
export function lease(l,now=Date.now()){const old=subscription(l,now);l.leaseUntil=now+LEASE_MS;if(!old)reset(l);return !old}
export function expire(l,now=Date.now()){if(l.leaseUntil&&l.leaseUntil<=now){l.leaseUntil=0;l.sequence=0;touch(l);return true}return false}
export function reset(l){l.subscription=(l.subscription||0)+1;l.sequence=0;touch(l);}
export function disconnectAccounts(l){l.sequence=0;touch(l)}
export function inheritAccounts(l,prior,now=Date.now()){
 if(!prior)return;
 for(const k of ['accounts','total','truncated','accountUpdatedAt','accountIndex','accountRevision','leaseUntil','subscription'])l[k]=prior[k];
 l.sequence=0;if(subscription(l,now))reset(l);else{l.leaseUntil=0;touch(l)}
}
export function clearAccounts(l){l.accounts=new Map();l.total=0;l.truncated=false;l.accountUpdatedAt=undefined;l.accountIndex=null;l.leaseUntil=0;l.sequence=0;touch(l)}
// Keep no more than 32 idle snapshots / 65536 idle rows, and discard snapshots after 15 minutes.
export function pruneAccountCaches(live,now=Date.now(),onChange=()=>{}){
 const idle=[];for(const l of live.values()){if(l.accountUpdatedAt===undefined)continue;
  if(now-l.accountUpdatedAt>=ACCOUNT_CACHE_MS){if(subscription(l,now)&&l.call&&!l.call.destroyed){l.accounts=new Map();l.total=0;l.truncated=false;l.accountUpdatedAt=undefined;l.accountIndex=null;reset(l); }else clearAccounts(l);onChange(l);continue}
  if(!subscription(l,now)||!l.call||l.call.destroyed)idle.push(l);
 }
 idle.sort((a,b)=>b.accountUpdatedAt-a.accountUpdatedAt);let rows=0;for(let i=0;i<idle.length;i++){const l=idle[i];rows+=l.accounts?.size||0;if(i>=32||rows>65536){clearAccounts(l);onChange(l)}}
}
function patchDirection(old,p){if(!p)return old;const mask=Number(p.mask);if(!old||!Number.isInteger(mask)||mask<1||mask>31)return null;const next={...old};for(const [i,k] of ['ceil','mode','measured','average','hot'].entries())if(mask&(1<<i))next[k]=k==='mode'?String(p[k]??''):Number(p[k]??0);return next}
export function acceptDelta(l,d,now=Date.now()){
 if(!subscription(l,now)||Number(d.subscription)!==l.subscription)return true;
 const seq=Number(d.sequence);if(!Number.isSafeInteger(seq)||seq!==l.sequence+1||!!d.full!==(l.sequence===0)||!validOperations(d))return false;
 // Validate against a separate map; a failed delta must never corrupt the published snapshot.
 const hasChanges=!!((d.removed||[]).length||(d.upsert||[]).length||(d.patches||[]).length);
 const next=d.full?new Map():hasChanges?new Map(l.accounts||[]):l.accounts;let membership=!!d.full;
 for(const r of d.removed||[])if(next.delete(key(r)))membership=true;
 for(const r of d.upsert||[]){if(typeof r.email!=='string'||typeof r.inbound!=='string')return false;const k=key(r);if(!next.has(k))membership=true;next.set(k,{...numbers(r),up:numbers(r.up),down:numbers(r.down)})}
 for(const p of d.patches||[]){const k=key(p),r=next.get(k),mask=Number(p.mask);if(!r||!Number.isInteger(mask)||mask<0||mask>3)return false;const up=patchDirection(r.up,p.up),down=patchDirection(r.down,p.down);if(!up||!down)return false;next.set(k,{...r,...(mask&1?{class:p.class}:{}),...(mask&2?{rate_kbit:Number(p.rate_kbit)}:{}),up,down})}
 const total=Number(d.total)||0,truncated=!!d.truncated;if(next.size>ACCOUNT_LIMIT||total<next.size||truncated!==(total>next.size))return false;
 const changed=d.full||membership||(d.upsert||[]).length||(d.patches||[]).length||l.total!==total||l.truncated!==truncated;
 l.accounts=next;l.sequence=seq;l.total=total;l.truncated=truncated;l.accountUpdatedAt=now;if(membership)l.accountIndex=null;if(changed)touch(l);return true
}
export function accountMeta(l,now=Date.now(),online=!!l?.ready&&!!l.call&&!l.call.destroyed&&now-l.last<30000){
 const has_snapshot=l?.accountUpdatedAt!==undefined;
 return {has_snapshot,pending:online&&!l.sequence,offline:!online,stale:has_snapshot&&(!online||!l.sequence||now-l.accountUpdatedAt>=ACCOUNT_STALE_MS),updated_at:l?.accountUpdatedAt??null,revision:l?.accountRevision||''};
}
export function summary(l,msg,now=Date.now()){l.telemetry??={status:null,inbounds:{}};if(msg.summary){const s=numbers(msg.summary);l.telemetry.status=s;recordHistory(l,{t:now,down:s.measured_down_kbit/1000,up:s.measured_up_kbit/1000,cpu:s.host_cpu_pct,ram:s.host_ram_used/1048576,process_cpu:s.process_cpu_pct,rss:s.process_rss_bytes/1048576,users:s.users,flows:s.flows});}if(msg.inbounds)l.telemetry.inbounds=Object.fromEntries((msg.inbounds.rows||[]).map(r=>[r.tag,{users:Number(r.users),flows:Number(r.flows)}]));}
function indexedAccounts(l){
 if(!l.accountIndex)l.accountIndex=[...(l.accounts?.entries()||[])].sort(([,a],[,b])=>a.email.localeCompare(b.email)||a.inbound.localeCompare(b.inbound)).map(([k,a])=>({k,search:`${a.email} ${a.inbound}`.toLowerCase()}));
 return l.accountIndex;
}
export function accountPage(l,params,now=Date.now(),online){
 const raw=Number(params.get('page')||1),sizeRaw=Number(params.get('size')||50),size=[25,50,100].includes(sizeRaw)?sizeRaw:50;
 const q=(params.get('q')||'').slice(0,256).toLowerCase(),mode=params.get('mode')||'all';
 const rows=[];for(const {k,search} of indexedAccounts(l)){if(!search.includes(q))continue;const a=l.accounts.get(k);if(mode==='all'||a.up?.mode===mode||a.down?.mode===mode)rows.push(a)}
 const matched=rows.length,page=Math.min(Math.max(1,Math.ceil(matched/size)),Number.isSafeInteger(raw)&&raw>0?raw:1);
 return {users:{accounts:rows.slice((page-1)*size,page*size),total:l.total||0,truncated:!!l.truncated,matched,page,size},...accountMeta(l,now,online)};
}
export function accountView(l,now=Date.now(),online){return {users:{accounts:[...(l.accounts?.values()||[])],total:l.total||0,truncated:!!l.truncated},status:l.telemetry?.status??null,inbounds:l.telemetry?.inbounds??{},...accountMeta(l,now,online)}}

// A revision is meaningful only for the same query. The UI sends since only for its last successful query.
export function accountResponse(l,params,now=Date.now(),online){
 const meta=accountMeta(l,now,online);
 if(params.has('page')&&meta.has_snapshot&&params.get('since')===meta.revision)return {...meta,unchanged:true};
 return params.has('page')?accountPage(l,params,now,online):accountView(l,now,online);
}

// Persist dirty minute aggregates and the bounded recent raw history, never account rows.
export function dirtyHistory(id,l){
 const r=l.minuteHistory,w=HISTORY_KEYS.length;if(!r)return [];
 return [...(l.dirtyMinutes||[])].flatMap(t=>{const i=Math.floor(t/BUCKET_MS)%HISTORY_BUCKETS,o=i*w;return r.times[i]===t?[{id,t,sums:Array.from(r.sums.slice(o,o+w)),counts:Array.from(r.counts.slice(o,o+w)),mins:Array.from(r.mins.slice(o,o+w)),maxs:Array.from(r.maxs.slice(o,o+w)),raw:(l.history||[]).filter(v=>Math.floor(v.t/BUCKET_MS)*BUCKET_MS===t)}]:[]});
}
export function restoreHistory(l,row){
 const w=HISTORY_KEYS.length,t=Number(row.t),s=row.sums,c=row.counts;
 if(!Number.isSafeInteger(t)||t<0||t%BUCKET_MS||!Array.isArray(s)||!Array.isArray(c)||s.length!==w||c.length!==w||s.some(v=>!Number.isFinite(v))||c.some(v=>!Number.isInteger(v)||v<0||v>65535))return;
 const r=l.minuteHistory??=newMinuteRing(w);const i=Math.floor(t/BUCKET_MS)%HISTORY_BUCKETS,o=i*w;if(r.times[i]>t)return;r.times[i]=t;r.sums.set(s,o);r.counts.set(c,o);for(let j=0;j<w;j++){r.mins[o+j]=Number.isFinite(row.mins?.[j])?row.mins[j]:NaN;r.maxs[o+j]=Number.isFinite(row.maxs?.[j])?row.maxs[j]:NaN}if(Array.isArray(row.raw)){l.history??=[];for(const v of row.raw.slice(0,60)){if(Number.isSafeInteger(v?.t)&&v.t>=t&&v.t<t+BUCKET_MS)l.history.push(v)}l.history.sort((a,b)=>a.t-b.t);if(l.history.length>HISTORY_LIMIT)l.history=l.history.slice(-HISTORY_LIMIT)}
}
