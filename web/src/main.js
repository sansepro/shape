import {mount} from 'svelte';
import '@fontsource-variable/onest';
import '@fontsource-variable/unbounded';
import './style.css';
import './theme.css';
import {initializeTheme} from './theme.js';
import App from './App.svelte';
initializeTheme();
mount(App,{target:document.getElementById('app')});
