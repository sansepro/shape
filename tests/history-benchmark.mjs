import {openStore} from '../controller/store.js';
import {archivedView} from '../controller/history.js';
import {DAY_MS,MINUTE_MS} from '../shared/history.js';
import {mkdtempSync,statSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';import {join} from 'node:path';import {performance} from 'node:perf_hooks';
const dir=mkdtempSync(join(tmpdir(),'shape-history-benchmark-')),path=join(dir,'db'),db=openStore(path),nodes=8,start=Date.UTC(2026,10,11),days=30;
const m=MINUTE_MS,d=DAY_MS,begin=performance.now();
const size=p=>{try{return statSync(p).size}catch{return 0}};
try{
 for(let day=0;day<days;day++){
  const rows=[];for(let i=0;i<1440;i++)for(let n=0;n<nodes;n++){
   const t=start+day*d+i*m;
   const vals=[(i*13+n*11+day*17)%970/3,(i*7+n)%130/4,(i*3+n)%100,650+(i*17+n*67)%2500,(i*5+n)%100,15+(i+n)%100,(i*19+n)%1500,(i*37+n)%30000];
   rows.push({id:`node-${n}`,t,sums:vals.map(v=>v*30),counts:vals.map(()=>30),mins:vals.map(v=>Math.max(0,v*.75)),maxs:vals.map(v=>v*1.25)});
  }
  db.saveHistory(rows,start+(day+1)*d-d);
 }
 const now=start+days*d;
 // A final minute contains real-looking short-term detail for 15 minutes per node.
 const raw=[];for(let i=0;i<15;i++)for(let n=0;n<nodes;n++){
  const t=now-(15-i)*m;const vals=[100.25,8.75,22.5,1024,15,32,1000,20000];
  raw.push({id:`node-${n}`,t,sums:vals.map(v=>v*30),counts:vals.map(()=>30),mins:vals,maxs:vals,raw:Array.from({length:30},(_,j)=>({t:t+j*2000,...Object.fromEntries(['down','up','cpu','ram','process_cpu','rss','users','flows'].map((k,kid)=>[k,vals[kid]]))}))});
 }
 db.saveHistory(raw,now-d);
 const t0=performance.now();const records=db.archivedHistory('node-0',now-30*d,now);const query=performance.now()-t0;
 const runs=[];let view;for(let j=0;j<20;j++){const begin=performance.now();view=archivedView(db,`node-${j%nodes}`,[],43200,now);runs.push(performance.now()-begin)}runs.sort((a,b)=>a-b);
 const stats={nodes,days,records_per_node:records.length,tiers:Object.fromEntries([m,5*m,15*m].map(interval=>[interval,records.filter(r=>r.interval===interval).length])),chart_points:view.rows.length,query_records_ms:query,query_and_aggregate_median_ms:runs[10],query_and_aggregate_max_ms:runs.at(-1),payload_bytes:Buffer.byteLength(JSON.stringify(view)),main_before_close_mib:size(path)/1048576,wal_before_close_mib:size(path+'-wal')/1048576,seed_seconds:(performance.now()-begin)/1000};
 db.close();stats.main_after_close_mib=size(path)/1048576;console.log(JSON.stringify(stats,null,2));
}finally{rmSync(dir,{recursive:true,force:true})}
