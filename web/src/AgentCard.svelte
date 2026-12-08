<script>
 import {Activity,Users,ChevronRight,ArrowDown,ArrowUp,Trash2} from 'lucide-svelte';
 import {compactCount,exactCount} from './format.js';
 export let node;export let condition=['—','muted'];export let onOpen=null;export let compact=false;export let onDelete=null;export let disabled=false;export let sortableCard=false;
 const fmt=(v,d=0)=>typeof v==='number'&&Number.isFinite(v)?v.toLocaleString('ru-RU',{maximumFractionDigits:d}):'—';
 const mib=v=>typeof v==='number'&&v>=0?(v>=1073741824?fmt(v/1073741824,1)+' ГиБ':fmt(v/1048576,1)+' МиБ'):'—';
 $: s=node.status;
</script>
<article data-sort-id={sortableCard?node.id:undefined} class="agent-card" class:compact class:clickable={!!onOpen}>
 {#if onOpen}<a class="card-link" href={`/agents/${node.id}/overview`} aria-label={'Открыть '+node.name} on:click={e=>{if(e.button===0&&!e.metaKey&&!e.ctrlKey&&!e.shiftKey&&!e.altKey){e.preventDefault();onOpen()}}}></a>{/if}
 <div class="agent-head"><span class="agent-symbol"><Activity size={21} strokeWidth={1.6}/></span><div class="agent-main"><div class="agent-name"><span class="agent-count" title={exactCount(s?.unique_accounts)}><Users size={13}/>{compactCount(s?.unique_accounts)}</span><span class={'agent-state '+condition[1]}>{condition[0]}</span><strong>{node.name}</strong></div><div class="agent-meta">ЦП {fmt(s?.host_cpu_pct,1)}% · {fmt(s?.host_cores)} яд. <span>RAM {mib(s?.host_ram_used)} / {mib(s?.host_ram_total)}</span></div></div>{#if onDelete}<button class="icon-button card-delete danger" type="button" title="Удалить агента" aria-label={'Удалить '+node.name} {disabled} on:click={onDelete}><Trash2 size={17}/></button>{/if}{#if onOpen}<span class="card-arrow" aria-hidden="true"><ChevronRight size={18}/></span>{/if}</div>
 <div class="agent-rates"><div><span><ArrowDown size={14}/>Загрузка</span><strong>{fmt(s?.measured_down_kbit/1000,1)} <small>Мбит/с</small></strong><div class="agent-meter"><i style:width={Math.min(100,Math.max(0,s?.load_down_pct||0))+'%'}></i></div></div><div><span><ArrowUp size={14}/>Отдача</span><strong>{fmt(s?.measured_up_kbit/1000,1)} <small>Мбит/с</small></strong><div class="agent-meter"><i style:width={Math.min(100,Math.max(0,s?.load_up_pct||0))+'%'}></i></div></div></div>
 <div class="agent-foot"><span title={exactCount(s?.flows)}>Соединения {compactCount(s?.flows)}</span><span>Ревизия {node.applied_revision}/{node.desired_revision}</span>{#if s?.dry_run}<span class="warn">Проверка</span>{/if}</div>
</article>
