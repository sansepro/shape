<script>
 import {onDestroy} from 'svelte';
 import {Check,CircleAlert,X,Layers} from 'lucide-svelte';
 export let items=[];
 export let onDismiss=()=>{};
 export let onExpanded=()=>{};
 let heights={},hover=false,focused=false,pinned=false;
 $: expanded=items.length>1&&(hover||focused||pinned);
 $: onExpanded(hover||focused||pinned);
 $: if(items.length<=1)pinned=false;
 $: sizes=items.map(t=>heights[t.id]||58);
 $: frontHeight=sizes[0]||58;
 $: stackHeight=expanded?sizes.reduce((sum,h)=>sum+h,0)+Math.max(0,items.length-1)*8:frontHeight+Math.max(0,items.length-1)*9;
 function measure(node,id){
   const update=()=>{const height=node.offsetHeight+2;if(height>0&&heights[id]!==height)heights={...heights,[id]:height}};
   const ro=new ResizeObserver(update);ro.observe(node);update();
   return {destroy(){ro.disconnect();const next={...heights};delete next[id];heights=next}};
 }
 function offset(index,all,open){return open?all.slice(0,index).reduce((sum,h)=>sum+h+8,0):index*9;}
 function focusOut(e){if(!e.currentTarget.contains(e.relatedTarget))focused=false;}
 onDestroy(()=>onExpanded(false));
</script>
<div class="toast-stack" class:expanded role="region" aria-label="Уведомления" style:height={`${stackHeight}px`} on:mouseenter={()=>hover=true} on:mouseleave={()=>hover=false} on:focusin={()=>focused=true} on:focusout={focusOut}>
 {#each items as t,i (t.id)}
  <div class="toast-layer" style:bottom={`${offset(i,sizes,expanded)}px`} style:height={`${expanded?sizes[i]:frontHeight}px`} style:z-index={10-i} style:transform={expanded?'scale(1)':`scale(${1-i*.035})`} aria-hidden={!expanded&&i>0?'true':undefined}>
   <div class={'toast-item '+t.type} use:measure={t.id} role="status">
    {#if t.type==='good'}<Check size={18}/>{:else}<CircleAlert size={18}/>{/if}
    <span>{t.message}</span>
    {#if i===0&&items.length>1}<button class="toast-expand icon-button" type="button" title={pinned?'Свернуть уведомления':'Показать все уведомления'} aria-label={pinned?'Свернуть уведомления':'Показать все уведомления'} aria-expanded={expanded} on:click={()=>pinned=!pinned}><Layers size={15}/><small>{items.length}</small></button>{/if}
    <button class="icon-button" type="button" tabindex={!expanded&&i>0?-1:0} aria-label="Закрыть уведомление" on:click={()=>onDismiss(t.id)}><X size={15}/></button>
   </div>
  </div>
 {/each}
</div>
