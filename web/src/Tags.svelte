<script>
 import {X} from 'lucide-svelte';
 import Pagination from './Pagination.svelte';
 import {appendTags} from './tag-values.js';
 export let values=[];
 let input='',page=1,search='';
 const size=50;
 $: matches=values.filter(v=>v.toLowerCase().includes(search.toLowerCase()));
 $: current=Math.min(page,Math.max(1,Math.ceil(matches.length/size)));
 $: visible=matches.slice((current-1)*size,current*size);
 function add(text=input){
   if(!text.trim()){input='';return;}
   const next=appendTags(values,text);
   input='';
   if(next.length===values.length)return;
   values=next;search='';page=Math.max(1,Math.ceil(values.length/size));
 }
 function remove(v){values=values.filter(x=>x!==v)}
 function key(e){
   if(e.isComposing)return;
   if(e.key==='Enter'||e.key===','||e.key===';'){e.preventDefault();add()}
   else if(e.key==='Backspace'&&!input&&visible.length){e.preventDefault();remove(visible.at(-1))}
 }
 function paste(e){
   const v=e.clipboardData?.getData('text')||'';
   if(/[\n\r,;]/.test(v)){
     e.preventDefault();
     const el=e.currentTarget;
     add(input.slice(0,el.selectionStart??input.length)+v+input.slice(el.selectionEnd??input.length));
   }
 }
</script>
<div class="tag-editor">
 {#if values.length>size||search}<input class="tag-search" aria-label="Поиск исключения" placeholder="Поиск email" bind:value={search} on:input={()=>page=1} on:keydown={e=>{if(e.key==='Enter')e.preventDefault()}}/>{/if}
 <div class="tag-field">
   {#each visible as v (v)}
     <span class="email-tag"><span>{v}</span><button type="button" title="Удалить" aria-label={'Удалить '+v} on:mousedown={e=>{if(e.button===0)e.preventDefault()}} on:click={()=>remove(v)}><X size={14}/></button></span>
   {/each}
   <input class="tag-input" aria-label="Добавить исключение" placeholder={values.length?'Добавить email…':'Введите email и нажмите Enter'} bind:value={input} autocomplete="off" spellcheck="false" on:keydown={key} on:paste={paste} on:blur={()=>add()}/>
 </div>
 {#if matches.length>size}<Pagination page={current} total={matches.length} {size} onPage={p=>page=p}/>{/if}
</div>
<style>
 .tag-field{display:flex;flex-wrap:wrap;align-items:center;gap:6px;min-height:44px;padding:6px 9px;border:1px solid var(--line-strong);border-radius:5px;background:var(--input,#080808);min-width:0;cursor:text}
 .tag-field:focus-within{border-color:var(--accent);outline:1px solid var(--accent)}
 .tag-field .email-tag{background:var(--surface-2);border-color:var(--line-strong);border-radius:5px;font-size:12px;gap:5px;padding:3px 6px;cursor:default}
 .tag-field .email-tag button{color:var(--muted);flex:none}
 .tag-field .email-tag button:hover{color:var(--bad)}
 .tag-field input.tag-input{flex:1 1 155px;min-width:0;width:0;min-height:28px;padding:3px 2px;background:transparent!important;border:0!important;outline:none!important;color:var(--text);font-size:12px}
 .tag-editor .tag-search{margin:0}
</style>
