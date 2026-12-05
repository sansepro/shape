<script>
 import {onMount,tick} from 'svelte';
 import {digitsOnly,completeCode,fillSlots} from './otp.js';
 export let value='';
 export let disabled=false;
 export let onComplete=()=>{};
 export let autofocus=true;
 let digits=Array(6).fill(''),fields=[];
 function focus(index){const el=fields[Math.max(0,Math.min(5,index))];if(el){el.focus();el.select()}}
 onMount(()=>{if(autofocus)tick().then(()=>focus(0))});
 function publish(next){digits=next;value=completeCode(next);if(value.length===6)onComplete(value)}
 function fill(raw,index){const clean=digitsOnly(raw);if(!clean)return;const next=fillSlots(digits,clean,index);publish(next.slots);if(!disabled)focus(next.focus)}
 function input(e,index){const raw=e.currentTarget.value,clean=digitsOnly(raw);if(clean.length>1){fill(clean,index);e.currentTarget.value=digits[index];return}const next=[...digits];next[index]=clean;e.currentTarget.value=clean;publish(next);if(clean&&index<5)focus(index+1)}
 function paste(e,index){e.preventDefault();const raw=e.clipboardData?.getData('text')||'';if(/^[0-9\s-]+$/.test(raw))fill(raw,index)}
 function key(e,index){if(e.key==='ArrowLeft'||e.key==='ArrowRight'){e.preventDefault();focus(index+(e.key==='ArrowLeft'?-1:1))}else if(e.key==='Backspace'&&!digits[index]&&index>0){e.preventDefault();const next=[...digits];next[index-1]='';publish(next);focus(index-1)}else if(e.key==='Home'||e.key==='End'){e.preventDefault();focus(e.key==='Home'?0:5)}}
</script>
<div class="otp-fields" role="group" aria-label="Шестизначный код">
 {#each digits as digit,i}
  <input class="otp-digit" class:otp-gap={i===3} bind:this={fields[i]} type="text" inputmode="numeric" autocomplete={i===0?'one-time-code':'off'} pattern="[0-9]*" aria-label={'Цифра '+(i+1)} {disabled} value={digit} on:input={e=>input(e,i)} on:paste={e=>paste(e,i)} on:keydown={e=>key(e,i)} on:focus={e=>e.currentTarget.select()} spellcheck="false"/>
 {/each}
</div>
