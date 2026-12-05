<script>
 import {onMount} from 'svelte';
 import {UserRound,LockKeyhole,ShieldCheck,ShieldOff,Copy,Check,KeyRound,X,ArrowRight,RefreshCw,Eye,EyeOff} from 'lucide-svelte';
 import QRCode from 'qrcode';
 import OtpInput from './OtpInput.svelte';
 export let api;export let onUser;export let notify;export let copy;
 let profile=null,loading=true,busy=false,error='',loadError='',action='',current='',login='',password='',repeat='',code='',setup=null,recovery=[],qr='',qrError='',epoch=0,showPassword=false;
 const titles={username:'Изменить логин',password:'Изменить пароль',enable:'Подключить 2FA',disable:'Отключить 2FA',recovery:'Резервные коды'};
 async function load(){loading=true;loadError='';try{profile=await api('/user')}catch(e){loadError=e.message}finally{loading=false}}
 onMount(()=>{load()});
 // Native dialog supplies focus trapping, inert background and focus restoration.
 function modal(node){node.showModal();return {destroy(){if(node.open)node.close()}}}
 function reset(next=''){action=next;current='';password='';repeat='';code='';setup=null;qr='';qrError='';error='';showPassword=false;epoch++;login=profile?.username||''}
 function close(){if(busy)return;const pending=setup?.challenge;reset();recovery=[];if(pending)api('/user/totp/cancel','POST',{challenge:pending}).catch(()=>{})}
 async function makeQR(uri){qr='';qrError='';try{const image=await QRCode.toDataURL(uri,{errorCorrectionLevel:'M',margin:4,width:320,color:{dark:'#000000',light:'#ffffff'}});if(setup?.uri===uri)qr=image}catch{if(setup?.uri===uri)qrError='Не удалось создать QR-код'}}
 async function submit(){if(busy)return;busy=true;error='';const confirming=action==='enable'&&!!setup;try{
  if(action==='password'&&password!==repeat)throw Error('Пароли не совпадают');
  if(confirming&&!/^\d{6}$/.test(code))throw Error('Введите 6 цифр');
  const data=confirming?{challenge:setup.challenge,code}:{current_password:current,code};
  if(action==='username')data.username=login;
  if(action==='password')data.password=password;
  const path=action==='enable'?(confirming?'totp/confirm':'totp/start'):action==='disable'?'totp/disable':action;
  const result=await api('/user/'+path,'POST',data);
  if(path==='totp/start'){setup=result;current='';code='';epoch++;await makeQR(result.uri);return}
  onUser(result.user||result.username||profile.username);
  if(result.recovery_codes){recovery=result.recovery_codes;profile={username:result.username||profile.username,totp_enabled:true,recovery_remaining:recovery.length};reset('recovery')}
  else{if(action==='username')profile={...profile,username:result.user||login};if(action==='disable')profile={...profile,totp_enabled:false,recovery_remaining:0};reset();await load()}
  notify('Настройки аккаунта сохранены');
 }catch(e){error=e.message;if(confirming){code='';epoch++;if(e.status===410){setup=null;qr='';qrError='';current=''}}}finally{busy=false}}
</script>
<div class="page-heading"><h1>Аккаунт</h1></div>
{#if loading&&!profile}<div class="panel accounts-loading" role="status" aria-label="Загрузка"><span class="spinner"></span></div>
{:else if profile}
 <div class="user-grid account-settings-grid">
  <section class="panel account-card">
   <div class="account-card-title"><span class="account-setting-icon"><UserRound size={21} strokeWidth={1.6}/></span><div><h2>Логин</h2><span class="muted account-value">{profile.username}</span></div></div>
   <button class="secondary" disabled={busy} on:click={()=>reset('username')}>Изменить</button>
  </section>
  <section class="panel account-card">
   <div class="account-card-title"><span class="account-setting-icon"><LockKeyhole size={21} strokeWidth={1.6}/></span><div><h2>Пароль</h2><span class="muted account-value">••••••••••••••••</span></div></div>
   <button class="secondary" disabled={busy} on:click={()=>reset('password')}>Изменить</button>
  </section>
  <section class="panel account-card factor-panel">
   <div class="account-factor-main"><div class="account-card-title"><span class="account-setting-icon"><ShieldCheck size={22} strokeWidth={1.6}/></span><div><h2>Двухфакторная аутентификация</h2><div class="account-factor-meta"><span class={'agent-state '+(profile.totp_enabled?'good':'muted')}>{profile.totp_enabled?'Включена':'Выключена'}</span><span class="muted">TOTP</span>{#if profile.totp_enabled}<span class="muted">Кодов восстановления: {profile.recovery_remaining}</span>{/if}</div></div></div></div>
   <button class={profile.totp_enabled?'secondary':'primary'} disabled={busy} on:click={()=>reset(profile.totp_enabled?'disable':'enable')}>{#if profile.totp_enabled}<ShieldOff size={16}/>Отключить{:else}<ShieldCheck size={16}/>Включить 2FA{/if}</button>
  </section>
 </div>
 {#if loadError}<div class="alert bad" role="alert">{loadError}</div><button class="secondary" on:click={load}>Повторить</button>{/if}
{:else}<div class="alert bad" role="alert">{loadError}</div><button class="secondary" on:click={load}>Повторить</button>{/if}

{#if action&&profile}
 <dialog class="modal account-dialog" class:recovery-dialog={action==='recovery'} use:modal aria-labelledby="account-dialog-title" on:cancel={e=>{e.preventDefault();close()}}>
  <div class="modal-header"><div><h2 id="account-dialog-title">{titles[action]}</h2>{#if action==='enable'}<div class="account-step">Шаг {setup?2:1} из 2</div>{/if}</div><button class="icon-button" title="Закрыть" aria-label="Закрыть" disabled={busy} on:click={close}><X size={20}/></button></div>
  {#if action==='recovery'}
   <div class="modal-body account-modal-body"><div class="recovery-note"><KeyRound size={20}/><span>Сохраните резервные коды. Каждый действует один раз.</span></div><div class="recovery-grid">{#each recovery as value}<code>{value}</code>{/each}</div><button class="secondary" on:click={()=>copy(recovery.join('\n'))}><Copy size={16}/>Скопировать коды</button></div>
   <div class="modal-footer"><button class="primary" on:click={close}>Готово<Check size={16}/></button></div>
  {:else}
   <form on:submit|preventDefault={submit}>
    <div class="modal-body account-modal-body">
     {#if action==='username'}<label class="field"><span class="field-label">Новый логин</span><input bind:value={login} required maxlength="80" autocomplete="username" disabled={busy}/></label>{/if}
     {#if action==='password'}<label class="field"><span class="field-label">Новый пароль</span><span class="password-field"><input type={showPassword?'text':'password'} value={password} on:input={e=>password=e.currentTarget.value} required minlength="16" autocomplete="new-password" disabled={busy}/><button class="icon-button" type="button" aria-label={showPassword?'Скрыть пароль':'Показать пароль'} on:click={()=>showPassword=!showPassword}>{#if showPassword}<EyeOff size={17}/>{:else}<Eye size={17}/>{/if}</button></span></label><label class="field"><span class="field-label">Повторите пароль</span><input type={showPassword?'text':'password'} value={repeat} on:input={e=>repeat=e.currentTarget.value} required minlength="16" autocomplete="new-password" disabled={busy}/></label>{/if}
     {#if setup}
      <div class="qr-section"><p class="muted">Отсканируйте QR-код в приложении-аутентификаторе.</p><div class="qr-box">{#if qr}<img src={qr} alt="QR-код настройки TOTP" width="224" height="224"/>{:else if qrError}<div class="qr-error"><span>{qrError}</span><button class="secondary" type="button" on:click={()=>makeQR(setup.uri)}><RefreshCw size={15}/>Повторить</button></div>{:else}<span class="spinner"></span>{/if}</div><details class="manual-factor"><summary>Ввести ключ вручную</summary><div class="token-line"><input class="mono" readonly value={setup.secret} aria-label="Ключ TOTP"/><button type="button" class="icon-button" title="Копировать ключ" on:click={()=>copy(setup.secret)}><Copy size={16}/></button></div><button type="button" class="secondary" on:click={()=>copy(setup.uri)}><Copy size={16}/>Скопировать URI</button></details></div>
      <div class="field"><span class="field-label">Код TOTP</span>{#key epoch}<OtpInput bind:value={code} disabled={busy}/>{/key}</div><span class="muted account-expiry">Код настройки действует 5 минут.</span>
     {:else}
      <label class="field"><span class="field-label">Текущий пароль</span><input type="password" bind:value={current} required autocomplete="current-password" disabled={busy}/></label>
      {#if profile.totp_enabled}<label class="field"><span class="field-label">Код 2FA или резервный код</span><input bind:value={code} required maxlength="20" autocomplete="one-time-code" spellcheck="false" disabled={busy}/></label>{/if}
     {/if}
     {#if error}<div class="alert bad" role="alert">{error}</div>{/if}
    </div>
    <div class="modal-footer"><button class="secondary" type="button" disabled={busy} on:click={close}>Отмена</button><button class="primary" type="submit" disabled={busy||(!!setup&&code.length!==6)}>{#if busy}<span class="spinner small-spinner"></span>Проверка…{:else if action==='enable'&&!setup}Продолжить<ArrowRight size={16}/>{:else if action==='enable'}Включить<Check size={16}/>{:else if action==='disable'}Отключить{:else}Сохранить<Check size={16}/>{/if}</button></div>
   </form>
  {/if}
 </dialog>
{/if}
