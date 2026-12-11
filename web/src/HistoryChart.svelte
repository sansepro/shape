<script>
 import {compactCount} from './format.js';
 export let title;export let unit='';export let rows=[];export let minutes=15;export let series=[];export let ceiling=0;export let endAt=0;export let step=2000;export let compactCounts=false;
 let hover=-1;
 const W=560,H=188,L=56,R=14,T=12,B=28;
 $: end=endAt||(rows.length?rows[rows.length-1].t:0);
 $: start=end-minutes*60000;
 $: points=rows.filter(r=>r.t>=start&&r.t<=end);
 $: showRange=minutes>1440;
 $: max=Math.max(1,ceiling||0,...points.flatMap(r=>series.map(s=>(showRange?Math.max(Number(r[s.key])||0,Number(r.max?.[s.key])||0):Number(r[s.key])||0))));
 $: scale=Math.ceil(max/4)*4;
 const fmt=v=>Number.isFinite(v)?v.toLocaleString('ru-RU',{maximumFractionDigits:1}):'—';
 const time=(t,long=false)=>new Date(t).toLocaleString('ru-RU',long?{day:'2-digit',month:'2-digit',hour:'2-digit',minute:'2-digit'}:{hour:'2-digit',minute:'2-digit'});
 const axisTime=(t,period)=>period>=10080?new Date(t).toLocaleDateString('ru-RU',{day:'2-digit',month:'2-digit'}):time(t,period>=1440);
 function rangePath(key,values,a,b,m){let d='';for(const r of values){const lo=r.min?.[key],hi=r.max?.[key];if(!Number.isFinite(lo)||!Number.isFinite(hi)||hi<=lo)continue;const x=px(r.t,a,b).toFixed(2);d+=`M${x} ${py(lo,m).toFixed(2)} V${py(hi,m).toFixed(2)} `}return d}
 const px=(t,a,b)=>L+(t-a)/Math.max(1,b-a)*(W-L-R);
 const py=(v,m)=>H-B-(Number(v)||0)/m*(H-T-B);
 function path(key,values,a,b,m,interval){let d='',prev=null;for(const r of values){if(!Number.isFinite(r[key])){prev=null;continue}const join=prev!==null&&r.t-prev<=Math.max(10000,interval*1.5);d+=`${join?'L':'M'}${px(r.t,a,b).toFixed(2)} ${py(r[key],m).toFixed(2)} ${join?'':'l0 0 '}`;prev=r.t}return d}
 function move(e){const box=e.currentTarget.getBoundingClientRect(),x=(e.clientX-box.left)/box.width*W;const t=start+(x-L)/(W-L-R)*(end-start);let best=-1,dist=Infinity;for(let i=0;i<points.length;i++){const d=Math.abs(points[i].t-t);if(d<dist){best=i;dist=d}}hover=dist<=Math.max(5000,step*.75)?best:-1}
</script>
<section class="panel chart-panel"><div class="panel-heading"><h2>{title}</h2><span class="grow"></span><small>{unit}</small></div><div class="chart-body">
 {#if points.length}<svg viewBox={`0 0 ${W} ${H}`} role="img" aria-label={title} on:pointermove={move} on:pointerleave={()=>hover=-1}>
 {#each [0,1,2,3,4] as n}<line x1={L} x2={W-R} y1={py(scale*n/4,scale)} y2={py(scale*n/4,scale)} stroke="var(--chart-grid)" stroke-dasharray="3 4"/><text x={L-8} y={py(scale*n/4,scale)+4} text-anchor="end">{compactCounts?compactCount(scale*n/4,1):fmt(scale*n/4)}</text>{/each}
 {#each [0,1,2,3] as n}<text x={px(start+(end-start)*n/3,start,end)} y={H-6} text-anchor={n===0?'start':n===3?'end':'middle'}>{axisTime(start+(end-start)*n/3,minutes)}</text>{/each}
 {#each series as item}{#if showRange}<path d={rangePath(item.key,points,start,end,scale)} fill="none" stroke={item.color} stroke-width="2" opacity=".28" vector-effect="non-scaling-stroke"/>{/if}<path d={path(item.key,points,start,end,scale,step)} fill="none" stroke={item.color} stroke-width="1.6" stroke-linecap="round" vector-effect="non-scaling-stroke"/>{/each}
 {#if hover>=0&&points[hover]}<line x1={px(points[hover].t,start,end)} x2={px(points[hover].t,start,end)} y1={T} y2={H-B} stroke="var(--chart-crosshair)"/>{#each series as item}{#if Number.isFinite(points[hover][item.key])}<circle cx={px(points[hover].t,start,end)} cy={py(points[hover][item.key],scale)} r="3" fill={item.color}/>{/if}{/each}{/if}
 </svg><div class="chart-legend">{#each series as item}<span><i style:background={item.color}></i>{item.label}<strong title={fmt((points[hover]||points[points.length-1])[item.key])}>{compactCounts?compactCount((points[hover]||points[points.length-1])[item.key],1):fmt((points[hover]||points[points.length-1])[item.key])}</strong></span>{/each}{#if hover>=0&&points[hover]}<small>{time(points[hover].t,minutes>=1440)}</small>{/if}</div>{:else}<div class="chart-empty">Нет данных</div>{/if}
 </div></section>
