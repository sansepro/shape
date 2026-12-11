<script>
 import {ChevronDown} from 'lucide-svelte';
 import {smartSelect} from './smart-select.js';
 export let options=[];
 export let value='';
 export let onChange=()=>{};
 export let disabled=false;
 export let label='Выбор';
 export let placeholder='Выберите значение';
 export let variant='';
 $: chosen=options.find(([key])=>Object.is(key,value));
</script>
<button type="button" class={'smart-select '+variant} role="combobox" aria-label={label} disabled={disabled||!options.length} use:smartSelect={{options,value,onChange,disabled:disabled||!options.length,label}}>
 <span class:placeholder={!chosen}>{chosen?chosen[1]:placeholder}</span><ChevronDown size={15}/>
</button>
