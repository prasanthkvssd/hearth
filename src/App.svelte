<script>
import {onMount} from 'svelte'; import {invoke} from '@tauri-apps/api/core'; import {open} from '@tauri-apps/plugin-dialog'; import {openUrl} from '@tauri-apps/plugin-opener';
let rows=$state([]), tab=$state('Services'), editing=$state(null), selected=$state(null), output=$state(''), error=$state(''), busy=$state(false), search=$state('');
let groups=$derived([...new Set(rows.map(r=>r.service.group||'Ungrouped'))]); let running=$derived(rows.filter(r=>r.state==='ready'||r.state==='running').length);
function active(row){return ['starting','ready','running','stopping'].includes(row.state)}
function message(e){return e?.message||String(e)}
function edit(service){editing={...service,port_policy:service.port_policy||(service.port?'fixed':'process')}}
async function refresh(){try{rows=await invoke('list');if(tab==='Active ports')output=await invoke('ports');else if(selected)output=(await invoke('logs',{id:selected})).join('\n');}catch(e){error=message(e)}}
onMount(()=>{invoke('startup_warning').then(w=>{if(w)error=w}).catch(()=>{});refresh();const t=setInterval(refresh,1500);return()=>clearInterval(t)});
async function action(fn){if(busy)return;busy=true;error='';try{await fn();await refresh()}catch(e){error=message(e)}finally{busy=false}}
function add(){editing={id:crypto.randomUUID(),name:'',folder:'',command:'',port:null,port_policy:'automatic',group:'Experiments'}}
async function browse(){try{const p=await open({directory:true,multiple:false});if(p&&editing)editing.folder=p}catch(e){error=message(e)}}
async function save(){await action(async()=>{await invoke('save',{service:{...editing,port:editing.port_policy==='fixed'?editing.port:null}});editing=null})}
async function control(id,cmd){await action(async()=>{if(cmd==='restart'){await invoke('stop',{id});await invoke('start',{id})}else await invoke(cmd,{id})})}
async function bulk(cmd){await action(async()=>{let failures=[];for(const r of rows){if((cmd==='start'&&!active(r))||(cmd==='stop'&&active(r))){try{await invoke(cmd,{id:r.service.id})}catch(e){failures.push(r.service.name+': '+message(e))}}}if(failures.length)throw failures.join('\n')})}
</script>
<div class="layout"><aside><h2>◈ DevHub</h2><small>LOCAL WORKSPACE</small>{#each ['Services','Active ports'] as t}<button class:active={tab===t} onclick={()=>{tab=t;output='';refresh()}}>{t==='Services'?'▤':'◎'} &nbsp;{t}</button>{/each}<footer>Local only · v0.1</footer></aside><main><header><div><small>WORKSPACE / {tab.toUpperCase()}</small><h1>{tab}</h1><p>{tab==='Services'?'Manage your development servers in one place.':'Listening TCP sockets on this machine.'}</p></div><button class="primary" onclick={add}>+ Add server</button></header>{#if error}<div class="error" role="alert">{error}<button onclick={()=>error=''}>Dismiss</button></div>{/if}
{#if tab==='Services'}<div class="stats"><article><small>Registered</small><strong>{rows.length}</strong></article><article><small>Running</small><strong class="green">{running}</strong></article><article><small>Starting</small><strong>{rows.filter(r=>r.state==='starting').length}</strong></article></div><div class="toolbar"><input placeholder="Search servers…" bind:value={search}/><button disabled={busy} onclick={()=>bulk('start')}>▷ Start all</button><button disabled={busy} onclick={()=>bulk('stop')}>□ Stop all</button></div>
{#if !rows.length}<div class="empty"><h2>No servers yet</h2><p>Add a project folder and a startup command to get started.</p><button class="primary" onclick={add}>Add your first server</button></div>{/if}
{#each groups as group}
  <h3>{group}</h3>
  <section>
    {#each rows.filter(r => (r.service.group || 'Ungrouped') === group && (r.service.name + ' ' + r.service.folder).toLowerCase().includes(search.toLowerCase())) as r (r.service.id)}
      <div class="service">
        <span class:online={r.state === 'ready' || r.state === 'running'} class="dot"></span>
        <div class="info">
          <b>{r.service.name}</b>
          <small>{r.service.folder}</small>
          <code>{r.service.command}</code>
        </div>
        <div class="meta">
          <small>{r.state[0].toUpperCase() + r.state.slice(1)}{r.pid ? ' · PID ' + r.pid : ''}</small>
          {#if r.error}<small class="failure">{r.error.message}</small>{/if}
          {#if r.url}
            <button onclick={() => action(() => openUrl(r.url))}>:{r.port} ↗</button>
          {/if}
        </div>
        <button onclick={() => { selected = r.service.id; output = ''; refresh() }}>Logs</button>
        <button disabled={busy} onclick={() => edit(r.service)}>Edit</button>
        {#if r.state === 'running' || r.state === 'ready'}
          <button aria-label={'Restart ' + r.service.name} disabled={busy} onclick={() => control(r.service.id, 'restart')}>↻</button>
        {/if}
        <button class:primary={!active(r)} disabled={busy || r.state === 'stopping'}
          onclick={() => control(r.service.id, active(r) ? 'stop' : 'start')}>
          {active(r) ? 'Stop' : 'Start'}
        </button>
      </div>
    {/each}
  </section>
{/each}
{#if selected}<section class="log"><div class="toolbar"><b>Logs · {rows.find(r=>r.service.id===selected)?.service.name||''}</b><button onclick={()=>{selected=null;output=''}}>Close</button></div><pre>{output||'No output yet.'}</pre></section>{/if}
{:else}<button onclick={refresh}>↻ Refresh</button><pre>{output||'No results yet.'}</pre><p>Port discovery is read-only. Process details depend on OS permissions.</p>{/if}</main></div>
{#if editing}<div class="overlay"><form onsubmit={e=>{e.preventDefault();save()}}><h2>{rows.some(r=>r.service.id===editing.id)?'Edit server':'Add server'}</h2><label>Name<input required bind:value={editing.name} placeholder="SvelteKit frontend"/></label><label>Project folder<div class="folder"><input required bind:value={editing.folder} placeholder="Absolute path"/><button type="button" onclick={browse}>Browse…</button></div></label><label>Startup command<input required bind:value={editing.command} placeholder='npm run dev -- --port "$PORT" --strictPort' /></label><label>Port policy<select bind:value={editing.port_policy}><option value="automatic">Automatic</option><option value="fixed">Fixed port</option><option value="process">Process only</option></select></label>{#if editing.port_policy==='fixed'}<label>Port<input type="number" required min="1" max="65535" bind:value={editing.port}/></label>{/if}{#if editing.port_policy==='automatic'}<small>Use the PORT environment variable in your startup command.</small>{/if}<label>Group<input bind:value={editing.group}/></label><small>Commands run with your user permissions. Only enter commands you trust.</small>{#if error}<p class="error">{error}</p>{/if}<div class="toolbar">{#if rows.some(r=>r.service.id===editing.id)}<button type="button" disabled={busy} onclick={()=>{if(confirm('Stop and remove this server?'))action(async()=>{await invoke('remove',{id:editing.id});editing=null;selected=null})}}>Delete</button>{/if}<span class="spacer"></span><button type="button" onclick={()=>editing=null}>Cancel</button><button class="primary" disabled={busy}>Save server</button></div></form></div>{/if}
<style>
:global(*){box-sizing:border-box}:global(body){margin:0;background:#101318;color:#e9edf4;font:14px system-ui,sans-serif}:global(button),:global(input){font:inherit}button{background:#242b36;border:1px solid #374151;color:#e9edf4;border-radius:7px;padding:9px 12px;cursor:pointer;white-space:nowrap}button:hover{background:#354052}button:disabled{opacity:.45;cursor:default}.primary{background:#8ce0bd;color:#10251d;border-color:#8ce0bd;font-weight:650}.primary:hover{background:#a6ebce}.layout{display:flex;min-height:100vh}aside{width:205px;flex-shrink:0;background:#171c24;border-right:1px solid #2b3441;padding:24px 16px;display:flex;flex-direction:column;gap:10px}aside h2{margin:0 0 28px;font-size:23px}aside button{text-align:left;border:0;background:transparent}aside button.active{background:#293643;color:#a0ebca}footer{margin-top:auto;color:#8793a5}main{padding:30px;flex:1;min-width:0}header{display:flex;justify-content:space-between;align-items:center;gap:12px}h1{font-size:30px;margin:8px 0}p,small{color:#a0adbf}small{display:block;font-size:12px}h3{font-size:13px;color:#a0adbf;margin:25px 0 10px}.stats{display:grid;grid-template-columns:repeat(3,1fr);gap:12px;margin:22px 0}article,section,.empty{background:#191f29;border:1px solid #2b3441;border-radius:10px;padding:16px}article strong{font-size:28px;display:block;margin-top:8px}.green{color:#8ce0bd}.toolbar{display:flex;align-items:center;gap:8px;margin:12px 0}.toolbar input{flex:1;min-width:80px}input{background:#10151d;color:#e9edf4;border:1px solid #384455;border-radius:7px;padding:10px;width:100%}.service{display:flex;gap:10px;align-items:center;padding:13px 0;border-bottom:1px solid #2b3441}.service:last-child{border:0}.info{flex:1;min-width:0}.info small,.info code{overflow:hidden;text-overflow:ellipsis;white-space:nowrap;display:block;margin-top:5px}.info code{color:#b6c7d8;font-size:11px}.dot{width:9px;height:9px;background:#697586;border-radius:50%;flex-shrink:0}.dot.online{background:#8ce0bd}.meta{text-align:right}.meta button{padding:4px 7px;margin-top:4px}.empty{text-align:center;padding:48px 12px}.log{margin-top:20px}.log .toolbar{justify-content:space-between}pre{background:#090d13;color:#c0d6c9;padding:16px;border-radius:8px;overflow:auto;max-height:330px;white-space:pre-wrap;overflow-wrap:anywhere;font:12px monospace}.overlay{position:fixed;inset:0;background:#0009;display:grid;place-items:center;padding:20px}form{background:#202733;border:1px solid #3c495a;border-radius:14px;padding:24px;width:min(520px,100%);max-height:95vh;overflow:auto}form h2{margin-top:0}label{display:block;margin:14px 0}label input,label select{margin-top:6px}select{display:block;width:100%;padding:10px;background:#10151d;color:inherit;border:1px solid #384455;border-radius:7px}.failure{color:#ffc2c2;max-width:28em}.folder{display:flex;gap:8px;align-items:end}.spacer{flex:1}.error{background:#47272b;color:#ffc2c2;padding:12px;border-radius:8px;white-space:pre-wrap}.error button{margin-left:8px}@media(max-width:900px){aside{width:145px}main{padding:18px}.service{flex-wrap:wrap}.info{min-width:160px}}
</style>
