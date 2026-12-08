<script>
 import {Sun,Moon} from 'lucide-svelte';
 import {applyTheme,readTheme} from './theme.js';
 let theme=typeof document!=='undefined'&&document.documentElement.dataset.theme?document.documentElement.dataset.theme:readTheme();
 $: label=theme==='dark'?'Светлая тема':'Тёмная тема';
 function toggle(){theme=applyTheme(theme==='dark'?'light':'dark')}
</script>
<button type="button" class="icon-button theme-toggle" title={label} aria-label={label} aria-pressed={theme==='light'} on:click={toggle}>
 {#if theme==='dark'}<Sun size={18}/>{:else}<Moon size={18}/>{/if}
</button>
