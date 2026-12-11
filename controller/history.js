import {MINUTE_MS,DAY_MS,historyPeriod} from '../shared/history.js';
export const HISTORY_KEYS=['down','up','cpu','ram','process_cpu','rss','users','flows'];
const width=HISTORY_KEYS.length;
export const floorBucket=(t,step)=>Math.floor(t/step)*step;
export const historyCutoffs=now=>({minute:floorBucket(now-DAY_MS,5*MINUTE_MS),five:floorBucket(now-7*DAY_MS,15*MINUTE_MS),fifteen:floorBucket(now-30*DAY_MS,15*MINUTE_MS),raw:now-16*MINUTE_MS});
export function validAggregate(row){
  return Array.isArray(row?.sums)&&Array.isArray(row.counts)&&row.sums.length===width&&row.counts.length===width&&row.sums.every(Number.isFinite)&&row.counts.every(c=>Number.isSafeInteger(c)&&c>=0);
}
export function newAggregate(t){return {t,sums:Array(width).fill(0),counts:Array(width).fill(0),mins:Array(width).fill(null),maxs:Array(width).fill(null)}}
// Unknown legacy extrema remain unknown, rather than inventing peaks from averages.
export function mergeAggregate(dest,src){
  if(!validAggregate(src))return dest;
  for(let j=0;j<width;j++){
    const count=src.counts[j];if(!count)continue;
    const lo=src.mins?.[j],hi=src.maxs?.[j],known=Number.isFinite(lo)&&Number.isFinite(hi)&&lo<=hi;
    const previous=dest.counts[j];
    dest.mins[j]=known?(previous?(Number.isFinite(dest.mins[j])?Math.min(dest.mins[j],lo):null):lo):null;
    dest.maxs[j]=known?(previous?(Number.isFinite(dest.maxs[j])?Math.max(dest.maxs[j],hi):null):hi):null;
    dest.sums[j]+=src.sums[j];dest.counts[j]+=count;
  }
  return dest;
}
export function aggregateView(records,minutes,now=Date.now()){
  const [period,,step]=historyPeriod(minutes),start=now-period*MINUTE_MS,bins=new Map();
  for(const row of records){
    if(!validAggregate(row)||!Number.isSafeInteger(row.t)||row.t>now||row.t+(row.interval||MINUTE_MS)<=start)continue;
    const t=Math.max(start,floorBucket(row.t,step));let bin=bins.get(t);
    if(!bin){bin=newAggregate(t);bins.set(t,bin)}mergeAggregate(bin,row);
  }
  const rows=[...bins.values()].sort((a,b)=>a.t-b.t).map(b=>{
    const row={t:b.t},min={},max={};
    for(let j=0;j<width;j++)if(b.counts[j]){
      const k=HISTORY_KEYS[j];row[k]=b.sums[j]/b.counts[j];
      if(Number.isFinite(b.mins[j])&&Number.isFinite(b.maxs[j])){min[k]=b.mins[j];max[k]=b.maxs[j]}
    }
    if(Object.keys(min).length){row.min=min;row.max=max}return row;
  }).filter(r=>HISTORY_KEYS.some(k=>Object.hasOwn(r,k)));
  return {rows,end:now,step};
}
// SQLite is authoritative for archived intervals; dirty minute snapshots replace,
// rather than add to, their persisted copies. Memory stays bounded to one query.
export function archivedView(store,id,dirty,minutes,now=Date.now()){
  const start=now-historyPeriod(minutes)[0]*MINUTE_MS;
  const rows=store.archivedHistory(id,start,now),byTime=new Map(rows.map(r=>[`${r.interval}:${r.t}`,r]));
  for(const r of dirty){
    if(r.t+MINUTE_MS<=start||r.t>now)continue;
    // Already compacted buckets are immutable; the normal live ring cannot reach them.
    if(byTime.has(`${5*MINUTE_MS}:${floorBucket(r.t,5*MINUTE_MS)}`)||byTime.has(`${15*MINUTE_MS}:${floorBucket(r.t,15*MINUTE_MS)}`))continue;
    byTime.set(`${MINUTE_MS}:${r.t}`,{...r,interval:MINUTE_MS});
  }
  return aggregateView(byTime.values(),minutes,now);
}
