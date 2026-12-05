<script>
 import {X,Plus} from 'lucide-svelte';
 import Pagination from './Pagination.svelte';
 export let values=[];let input='',page=1,search='';
 $: matches=values.filter(v=>v.toLowerCase().includes(search.toLowerCase()));
 $: current=Math.min(page,Math.max(1,Math.ceil(matches.length/50)));
 $: visible=matches.slice((current-1)*50,current*50);
 function add(text=input){const additions=text.split(/[\n,;]+/).map(v=>v.trim()).filter(Boolean);values=[...new Set([...values,...additions])];input='';search='';page=Math.max(1,Math.ceil(values.length/50))}
 function key(e){if(e.key==='Enter'||e.key===','){e.preventDefault();add()}else if(e.key==='Backspace'&&!input&&values.length)values=values.slice(0,-1)}
 function paste(e){const v=e.clipboardData?.getData('text')||'';if(/[\n,;]/.test(v)){e.preventDefault();add(v)}}
</script>
<div class="tag-editor">{#if values.length>50||search}<input class="tag-search" aria-label="Поиск исключения" placeholder="Поиск email" bind:value={search} on:input={()=>page=1}/>{/if}<div class="tag-list">{#each visible as v (v)}<span class="email-tag"><span>{v}</span><button type="button" title="Удалить" aria-label={'Удалить '+v} on:click={()=>values=values.filter(x=>x!==v)}><X size={14}/></button></span>{/each}</div>{#if matches.length>50}<Pagination page={current} total={matches.length} size={50} onPage={p=>page=p}/>{/if}<div class="tag-entry"><input aria-label="Email Xray" placeholder="Email Xray" bind:value={input} on:keydown={key} on:paste={paste}/><button type="button" class="secondary" on:click={()=>add()}><Plus size={16}/>Добавить</button></div></div>
