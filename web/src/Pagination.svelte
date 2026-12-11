<script>
 import {ChevronLeft,ChevronRight} from 'lucide-svelte';
 import Select from './Select.svelte';
 export let page=1;export let total=0;export let size=50;export let onPage=()=>{};export let onSize=null;
 $: pages=Math.max(1,Math.ceil(total/size));
 $: current=Math.min(Math.max(1,page),pages);
</script>
<div class="pagination"><span>{total?(current-1)*size+1:0}–{Math.min(current*size,total)} из {total.toLocaleString('ru-RU')}</span><div class="pagination-controls">{#if onSize}<Select variant="page-size-select" label="Строк на странице" value={size} options={[[25,'25'],[50,'50'],[100,'100']]} onChange={onSize}/>{/if}<button type="button" class="icon-button" aria-label="Предыдущая страница" disabled={current<=1} on:click={()=>onPage(current-1)}><ChevronLeft size={16}/></button><span>{current} / {pages}</span><button type="button" class="icon-button" aria-label="Следующая страница" disabled={current>=pages} on:click={()=>onPage(current+1)}><ChevronRight size={16}/></button></div></div>
