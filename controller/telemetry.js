// Bounded in-memory telemetry. No account payload is retained without a live lease.
export const LEASE_MS=12000;
export const HISTORY_LIMIT=450;
export const HISTORY_MINUTES=[5,15,60,360,1440];
export const HISTORY_BUCKETS=1440, BUCKET_MS=60000;
export const HISTORY_KEYS=['down','up','cpu','ram','process_cpu','rss','users','flows'];
// At most 450 raw samples and 1440 minute averages per node. No synthetic samples.
export function recordHistory(l,row){
  l.history??=[];if(l.history.length&&row.t-l.history.at(-1).t<1500)return;
  l.history.push(row);if(l.history.length>HISTORY_LIMIT)l.history.shift();
  // Ring indexed by absolute minute. Typed arrays bound memory even at 1000 agents.
  const width=HISTORY_KEYS.length;
  l.minuteHistory??={times:new Float64Array(HISTORY_BUCKETS).fill(-1),sums:new Float64Array(HISTORY_BUCKETS*width),counts:new Uint16Array(HISTORY_BUCKETS*width)};
  const ring=l.minuteHistory,t=Math.floor(row.t/BUCKET_MS)*BUCKET_MS,i=Math.floor(t/BUCKET_MS)%HISTORY_BUCKETS,offset=i*width;
  if(ring.times[i]!==t){l.dirtyMinutes?.delete(ring.times[i]);ring.times[i]=t;ring.sums.fill(0,offset,offset+width);ring.counts.fill(0,offset,offset+width)}
  for(let j=0;j<width;j++){const v=row[HISTORY_KEYS[j]];if(Number.isFinite(v)){ring.sums[offset+j]+=v;ring.counts[offset+j]++}}
  (l.dirtyMinutes??=new Set()).add(t);

}
export function historyView(l,minutes=15,now=Date.now()){
  const period=HISTORY_MINUTES.includes(minutes)?minutes:15,start=now-period*60000;
  const step=period<=15?2000:period<=60?60000:period<=360?60000:300000;
  if(period<=15)return {rows:(l?.history||[]).filter(r=>r.t>=start&&r.t<=now),end:now,step};
  const bins=new Map(),ring=l?.minuteHistory,width=HISTORY_KEYS.length;
  if(ring){const first=Math.floor(start/BUCKET_MS)*BUCKET_MS;for(let minute=first;minute<=now;minute+=BUCKET_MS){const i=Math.floor(minute/BUCKET_MS)%HISTORY_BUCKETS;if(ring.times[i]!==minute)continue;const t=Math.max(start,Math.floor(minute/step)*step);let dest=bins.get(t);if(!dest){dest={t,sums:new Float64Array(width),counts:new Uint32Array(width)};bins.set(t,dest)}for(let j=0;j<width;j++){dest.sums[j]+=ring.sums[i*width+j];dest.counts[j]+=ring.counts[i*width+j]}}}
  return {rows:[...bins.values()].map(b=>({t:b.t,...Object.fromEntries(HISTORY_KEYS.flatMap((k,j)=>b.counts[j]?[[k,b.sums[j]/b.counts[j]]]:[]))})),end:now,step};
}

const key=r=>JSON.stringify([r.inbound,r.email]);
const numbers=(v)=>Object.fromEntries(Object.entries(v||{}).map(([k,x])=>[k,typeof x==='string'&&/^\d+$/.test(x)&&!['email','inbound','tag','class','mode','unix_socket','event_backend','network_backend','classifier_backend'].includes(k)?Number(x):x]));
export function subscription(l,now=Date.now()){return l.leaseUntil>now?l.subscription:0}
export function lease(l,now=Date.now()){const old=subscription(l,now);l.leaseUntil=now+LEASE_MS;if(!old){l.subscription=(l.subscription||0)+1;l.sequence=0;l.accounts=new Map();l.total=0;l.truncated=false;}return !old}
export function expire(l,now=Date.now()){if(l.leaseUntil&&l.leaseUntil<=now){l.leaseUntil=0;l.accounts=new Map();l.sequence=0;l.total=0;l.truncated=false;return true}return false}
export function reset(l){l.subscription=(l.subscription||0)+1;l.sequence=0;l.accounts=new Map();l.total=0;l.truncated=false;}
function patchDirection(old,p){if(!p)return old;const mask=Number(p.mask);if(!old||!Number.isInteger(mask)||mask<1||mask>31)return null;const next={...old};for(const [i,k] of ['ceil','mode','measured','average','hot'].entries())if(mask&(1<<i))next[k]=k==='mode'?String(p[k]??''):Number(p[k]??0);return next}
export function acceptDelta(l,d,now=Date.now()){if(!subscription(l,now)||Number(d.subscription)!==l.subscription)return true;const seq=Number(d.sequence);if(!Number.isSafeInteger(seq)||seq!==l.sequence+1||!!d.full!==(l.sequence===0))return false;if(d.full)l.accounts=new Map();for(const r of d.removed||[])l.accounts.delete(key(r));for(const r of d.upsert||[]){if(typeof r.email!=='string'||typeof r.inbound!=='string')return false;l.accounts.set(key(r),{...numbers(r),up:numbers(r.up),down:numbers(r.down)})}for(const p of d.patches||[]){const k=key(p),r=l.accounts.get(k),mask=Number(p.mask);if(!r||!Number.isInteger(mask)||mask<0||mask>3)return false;const up=patchDirection(r.up,p.up),down=patchDirection(r.down,p.down);if(!up||!down)return false;l.accounts.set(k,{...r,...(mask&1?{class:p.class}:{}),...(mask&2?{rate_kbit:Number(p.rate_kbit)}:{}),up,down})}if(l.accounts.size>4096)return false;l.sequence=seq;l.total=Number(d.total)||0;l.truncated=!!d.truncated;return true}
export function summary(l,msg,now=Date.now()){l.telemetry??={status:null,inbounds:{}};if(msg.summary){const s=numbers(msg.summary);l.telemetry.status=s;recordHistory(l,{t:now,down:s.measured_down_kbit/1000,up:s.measured_up_kbit/1000,cpu:s.host_cpu_pct,ram:s.host_ram_used/1048576,process_cpu:s.process_cpu_pct,rss:s.process_rss_bytes/1048576,users:s.users,flows:s.flows});}if(msg.inbounds)l.telemetry.inbounds=Object.fromEntries((msg.inbounds.rows||[]).map(r=>[r.tag,{users:Number(r.users),flows:Number(r.flows)}]));}
export function accountPage(l,params){const raw=Number(params.get('page')||1),sizeRaw=Number(params.get('size')||50);const size=[25,50,100].includes(sizeRaw)?sizeRaw:50;const q=(params.get('q')||'').slice(0,256).toLowerCase(),mode=params.get('mode')||'all';const rows=[...(l.accounts?.values()||[])].filter(a=>`${a.email} ${a.inbound}`.toLowerCase().includes(q)&&(mode==='all'||a.up?.mode===mode||a.down?.mode===mode));rows.sort((a,b)=>a.email.localeCompare(b.email)||a.inbound.localeCompare(b.inbound));const matched=rows.length,page=Math.min(Math.max(1,Math.ceil(matched/size)),Number.isSafeInteger(raw)&&raw>0?raw:1);return {users:{accounts:rows.slice((page-1)*size,page*size),total:l.total||0,truncated:!!l.truncated,matched,page,size},pending:!l.sequence};}
export function accountView(l){return {users:{accounts:[...(l.accounts?.values()||[])],total:l.total||0,truncated:!!l.truncated},status:l.telemetry?.status??null,inbounds:l.telemetry?.inbounds??{},pending:!l.sequence}}

// Persist only dirty aggregates, never individual account rows or raw samples.
export function dirtyHistory(id,l){
 const r=l.minuteHistory,w=HISTORY_KEYS.length;if(!r)return [];
 return [...(l.dirtyMinutes||[])].flatMap(t=>{const i=Math.floor(t/BUCKET_MS)%HISTORY_BUCKETS,o=i*w;return r.times[i]===t?[{id,t,sums:Array.from(r.sums.slice(o,o+w)),counts:Array.from(r.counts.slice(o,o+w)),raw:(l.history||[]).filter(v=>Math.floor(v.t/BUCKET_MS)*BUCKET_MS===t)}]:[]});
}
export function restoreHistory(l,row){
 const w=HISTORY_KEYS.length,t=Number(row.t),s=row.sums,c=row.counts;
 if(!Number.isSafeInteger(t)||t<0||t%BUCKET_MS||!Array.isArray(s)||!Array.isArray(c)||s.length!==w||c.length!==w||s.some(v=>!Number.isFinite(v))||c.some(v=>!Number.isInteger(v)||v<0||v>65535))return;
 const r=l.minuteHistory??={times:new Float64Array(HISTORY_BUCKETS).fill(-1),sums:new Float64Array(HISTORY_BUCKETS*w),counts:new Uint16Array(HISTORY_BUCKETS*w)};const i=Math.floor(t/BUCKET_MS)%HISTORY_BUCKETS,o=i*w;if(r.times[i]>t)return;r.times[i]=t;r.sums.set(s,o);r.counts.set(c,o);if(Array.isArray(row.raw)){l.history??=[];for(const v of row.raw.slice(0,60)){if(Number.isSafeInteger(v?.t)&&v.t>=t&&v.t<t+BUCKET_MS)l.history.push(v)}l.history.sort((a,b)=>a.t-b.t);if(l.history.length>HISTORY_LIMIT)l.history=l.history.slice(-HISTORY_LIMIT)}
}
