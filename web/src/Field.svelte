<script>
 export let field;export let value;export let onChange;export let disabled=false;
</script>
<label class="field" class:disabled>
 <span class="field-label">{field.label}{#if field.unit}<small>{field.unit}</small>{/if}</span>
 {#if field.type==='select'}
 <select {disabled} {value} on:change={e=>onChange(e.currentTarget.value)}>{#each field.options as option}<option value={option[0]}>{option[1]}</option>{/each}</select>
 {:else if field.type==='boolean'}
 <span class="switch-line"><input type="checkbox" class="switch" checked={!!value} {disabled} on:change={e=>onChange(e.currentTarget.checked)}/><span>{value?'Включено':'Выключено'}</span></span>
 {:else if field.type==='number'}
 <input type="number" {disabled} {value} min={field.min} max={field.max} step={field.step===1?1:'any'} on:input={e=>onChange(e.currentTarget.value===''?null:Number(e.currentTarget.value))}/>
 {:else}
 <input type="text" {disabled} {value} on:input={e=>onChange(e.currentTarget.value)}/>
 {/if}
</label>
