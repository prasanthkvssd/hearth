<script>
import McpPanel from './McpPanel.svelte';
import {checkCommand} from './portCheck.js';
const tabs = [
  {name: 'Services', icon: '▤', description: 'Manage your development servers in one place.'},
  {name: 'Active ports', icon: '◎', description: 'Listening TCP sockets on this machine.'},
  {name: 'MCP', icon: '⇄', description: 'Local agent access and available tools.'},
];
const policyHints = {
  automatic: 'The server picks its port, as in a terminal, and Hearth follows it. Put $PORT in the command to have Hearth choose a free one.',
  fixed: 'The server must listen on this port. Hearth names the process holding it, or the port the server used instead.',
  process: 'Hearth tracks the process only. There is no URL, so agents cannot start it with ensure_running.',
};
import {onMount, tick} from 'svelte'; import {invoke} from '@tauri-apps/api/core'; import {open} from '@tauri-apps/plugin-dialog'; import {openUrl} from '@tauri-apps/plugin-opener';
let rows=$state([]), tab=$state('Services'), editing=$state(null), selected=$state(null), output=$state(''), error=$state(''), formError=$state(''), busy=$state(false), search=$state('');
let ports=$state(''), portsLoading=$state(false), logSection=$state(), logPre=$state(), followLog=true;
let query=$derived(search.trim().toLowerCase());
let portCheck=$derived(editing&&checkCommand(editing));
let visible=$derived(rows.filter(r=>(r.service.name+' '+r.service.folder+' '+groupOf(r)).toLowerCase().includes(query)));
let groups=$derived([...new Set(visible.map(groupOf))]);
let running=$derived(rows.filter(live).length);
let canStart=$derived(rows.some(r=>!active(r))), canStop=$derived(rows.some(r=>active(r)&&r.state!=='stopping'));
function groupOf(row){return row.service.group||'Ungrouped'}
function policyOf(service){return service.port_policy||(service.port?'fixed':'process')}
function live(row){return row.state==='ready'||row.state==='running'}
function portCell(row){
  if(active(row)&&row.port)return {text:':'+row.port,live:live(row),hint:live(row)?'Listening port':'Assigned port, waiting for the server'};
  const policy=policyOf(row.service);
  if(policy==='fixed'&&row.service.port)return {text:':'+row.service.port,hint:'Fixed port'};
  if(policy==='automatic')return {text:'auto',hint:'Port assigned when the server starts'};
  return {text:'—',hint:'Process only: no port'};
}
function active(row){return ['starting','ready','running','stopping'].includes(row.state)}
function message(e){return e?.message||String(e)}
function edit(service){formError='';editing={...service,port_policy:policyOf(service)}}
async function refresh(){if(tab!=='Services')return;try{rows=await invoke('list');if(selected)output=(await invoke('logs',{id:selected})).join('\n');}catch(e){error=message(e)}}
async function loadPorts(){portsLoading=true;try{ports=await invoke('ports')}catch(e){error=message(e)}finally{portsLoading=false}}
function show(name){tab=name;selected=null;output='';if(name==='Active ports')loadPorts();else refresh()}
async function showLogs(id){selected=id;output='';followLog=true;await refresh();await tick();logSection?.scrollIntoView({block:'nearest',behavior:'smooth'})}
// Keep the newest log lines in view unless the reader has scrolled up.
$effect(()=>{output;if(logPre&&followLog)logPre.scrollTop=logPre.scrollHeight});
function modal(node){node.showModal()}
onMount(()=>{invoke('startup_warning').then(w=>{if(w)error=w}).catch(()=>{});refresh();const t=setInterval(refresh,1500);return()=>clearInterval(t)});
async function action(fn,inForm=false){if(busy)return;busy=true;if(inForm)formError='';else error='';try{await fn();await refresh()}catch(e){if(inForm)formError=message(e);else error=message(e)}finally{busy=false}}
function add(){formError='';editing={id:crypto.randomUUID(),name:'',folder:'',command:'',port:null,port_policy:'automatic',group:'Experiments'}}
async function browse(){try{const p=await open({directory:true,multiple:false});if(p&&editing)editing.folder=p}catch(e){formError=message(e)}}
function applyFix(fix){Object.assign(editing,fix.apply)}
async function save(){if(portCheck?.level==='error'){formError='Resolve the port contradiction before saving.';return}await action(async()=>{await invoke('save',{service:{...editing,port:editing.port_policy==='fixed'?editing.port:null}});editing=null},true)}
function remove(){if(confirm('Stop and remove this server?'))action(async()=>{await invoke('remove',{id:editing.id});if(selected===editing.id){selected=null;output=''}editing=null},true)}
async function control(id,cmd){await action(async()=>{if(cmd==='restart'){await invoke('stop',{id});await invoke('start',{id})}else await invoke(cmd,{id})})}
async function bulk(cmd){await action(async()=>{let failures=[];for(const r of rows){if((cmd==='start'&&!active(r))||(cmd==='stop'&&active(r))){try{await invoke(cmd,{id:r.service.id})}catch(e){failures.push(r.service.name+': '+message(e))}}}if(failures.length)throw failures.join('\n')})}
</script>
<div class="layout"><aside><h2>◈ Hearth</h2><small>LOCAL WORKSPACE</small>
  <nav aria-label="Sections">
    {#each tabs as item}
      <button class:active={tab === item.name} aria-current={tab === item.name ? 'page' : undefined} onclick={() => show(item.name)}>
        <span aria-hidden="true">{item.icon}</span> &nbsp;{item.name}
      </button>
    {/each}
  </nav>
  <footer>Local only · v0.1</footer></aside><main>
  <header>
    <div><small>WORKSPACE / {tab.toUpperCase()}</small><h1>{tab}</h1><p>{tabs.find(item => item.name === tab).description}</p></div>
    {#if tab === 'Services'}<button class="primary" onclick={add}>+ Add server</button>{/if}
  </header>
  {#if error}<div class="error" role="alert"><span>{error}</span><button onclick={() => error = ''}>Dismiss</button></div>{/if}
{#if tab==='Services'}<div class="stats"><article><small>Registered</small><strong>{rows.length}</strong></article><article><small>Running</small><strong class="green">{running}</strong></article><article><small>Starting</small><strong>{rows.filter(r=>r.state==='starting').length}</strong></article></div>
<div class="toolbar">
  <input type="search" aria-label="Search servers" placeholder="Search servers…" bind:value={search}/>
  <button disabled={busy || !canStart} onclick={() => bulk('start')}>▷ Start all</button>
  <button disabled={busy || !canStop} onclick={() => bulk('stop')}>□ Stop all</button>
</div>
{#if !rows.length}<div class="empty"><h2>No servers yet</h2><p>Add a project folder and a startup command to get started.</p><button class="primary" onclick={add}>Add your first server</button></div>
{:else if !visible.length}<div class="empty"><h2>No matching servers</h2><p>Nothing matches “{search.trim()}” by name, folder or group.</p><button onclick={() => search = ''}>Clear search</button></div>{/if}
{#each groups as group}
  <h3>{group}</h3>
  <section>
    {#each visible.filter(r => groupOf(r) === group) as r (r.service.id)}
      {@const name = r.service.name}
      {@const port = portCell(r)}
      <div class="service" class:selected={selected === r.service.id}>
        <span class="dot {r.state}" aria-hidden="true"></span>
        <div class="info">
          <b>{name}</b>
          <small title={r.service.folder}>{r.service.folder}</small>
          <code title={r.service.command}>{r.service.command}</code>
        </div>
        <div class="status">
          <span class="state {r.state}">{r.state[0].toUpperCase() + r.state.slice(1)}</span>
          {#if r.pid}<small>PID {r.pid}</small>{/if}
        </div>
        <div class="port" class:live={port.live} title={port.hint}><span class="visually-hidden">Port </span>{port.text}</div>
        <div class="actions">
          <!-- Empty slots keep every row's buttons in the same columns. -->
          {#if r.url}
            <button aria-label={'Open ' + name + ' at ' + r.url} title={r.url} onclick={() => action(() => openUrl(r.url))}>Open ↗</button>
          {:else}<button class="slot" tabindex="-1" aria-hidden="true" disabled>Open ↗</button>{/if}
          <button aria-label={'Logs for ' + name} aria-pressed={selected === r.service.id} onclick={() => showLogs(r.service.id)}>Logs</button>
          <button aria-label={'Edit ' + name} disabled={busy} onclick={() => edit(r.service)}>Edit</button>
          {#if live(r)}
            <button aria-label={'Restart ' + name} title="Restart" disabled={busy} onclick={() => control(r.service.id, 'restart')}>↻</button>
          {:else}<button class="slot" tabindex="-1" aria-hidden="true" disabled>↻</button>{/if}
          <button class="toggle" class:primary={!active(r)} aria-label={(active(r) ? 'Stop ' : 'Start ') + name} disabled={busy || r.state === 'stopping'}
            onclick={() => control(r.service.id, active(r) ? 'stop' : 'start')}>
            {active(r) ? 'Stop' : 'Start'}
          </button>
        </div>
        {#if r.error}<p class="failure" role="status">{r.error.message}</p>{/if}
      </div>
    {/each}
  </section>
{/each}
{#if selected}<section class="log" bind:this={logSection} aria-label="Logs">
  <div class="toolbar"><b>Logs · {rows.find(r=>r.service.id===selected)?.service.name||''}</b><button onclick={()=>{selected=null;output=''}}>Close</button></div>
  <!-- Scrollable output must be keyboard-focusable to scroll without a mouse. -->
  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
  <pre bind:this={logPre} tabindex="0" onscroll={() => followLog = logPre.scrollTop + logPre.clientHeight >= logPre.scrollHeight - 8}>{output||'No output yet.'}</pre>
</section>{/if}
{:else if tab==='MCP'}<McpPanel/>
{:else}<button disabled={portsLoading} onclick={loadPorts}>↻ {portsLoading ? 'Refreshing…' : 'Refresh'}</button>
<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<pre tabindex="0">{ports||(portsLoading?'Loading…':'No results yet.')}</pre><p>Port discovery is read-only. Process details depend on OS permissions.</p>{/if}</main></div>
{#if editing}<dialog use:modal aria-labelledby="form-title" oncancel={e => { e.preventDefault(); editing = null }}>
<form onsubmit={e=>{e.preventDefault();save()}}>
  <h2 id="form-title">{rows.some(r=>r.service.id===editing.id)?'Edit server':'Add server'}</h2>
  <label>Name<input required bind:value={editing.name} placeholder="SvelteKit frontend"/></label>
  <label>Project folder<div class="folder"><input required bind:value={editing.folder} placeholder="Absolute path"/><button type="button" onclick={browse}>Browse…</button></div></label>
  <label>Startup command<input required bind:value={editing.command} placeholder='npm run dev -- --port "$PORT" --strictPort' /></label>
  <label>Port policy<select bind:value={editing.port_policy} aria-describedby="policy-hint"><option value="automatic">Automatic</option><option value="fixed">Fixed port</option><option value="process">Process only</option></select></label>
  {#if editing.port_policy==='fixed'}<label>Port<input type="number" required min="1" max="65535" bind:value={editing.port}/></label>{/if}
  <small id="policy-hint">{policyHints[editing.port_policy]}</small>
  {#if portCheck}<div class="check {portCheck.level}" role={portCheck.level==='error'?'alert':'status'}>
    <p>{portCheck.text}</p>
    {#if portCheck.suggestion}<code>{portCheck.suggestion}</code>{/if}
    {#if portCheck.fixes.length}<div class="fixes">{#each portCheck.fixes as fix}<button type="button" onclick={()=>applyFix(fix)}>{fix.label}</button>{/each}</div>{/if}
  </div>{/if}
  <label>Group<input bind:value={editing.group}/></label>
  <small>Commands run with your user permissions. Only enter commands you trust.</small>
  {#if rows.some(r => r.service.id === editing.id && active(r))}<p class="note">This server is running. Saved changes apply after you restart it.</p>{/if}
  {#if formError}<p class="error" role="alert">{formError}</p>{/if}
  <div class="toolbar">
    {#if rows.some(r=>r.service.id===editing.id)}<button type="button" disabled={busy} onclick={remove}>Delete</button>{/if}
    <span class="spacer"></span><button type="button" onclick={()=>editing=null}>Cancel</button><button class="primary" disabled={busy}>Save server</button>
  </div>
</form></dialog>{/if}
<style>
:global(*){box-sizing:border-box}:global(body){margin:0;background:#101318;color:#e9edf4;font:14px system-ui,sans-serif}:global(button),:global(input){font:inherit}:global(:focus-visible){outline:2px solid #b5d9ff;outline-offset:2px}button{background:#242b36;border:1px solid #374151;color:#e9edf4;border-radius:7px;padding:9px 12px;cursor:pointer;white-space:nowrap}button:hover{background:#354052}button:disabled{opacity:.45;cursor:default}.primary{background:#8ce0bd;color:#10251d;border-color:#8ce0bd;font-weight:650}.primary:hover{background:#a6ebce}.layout{display:flex;min-height:100vh}aside{width:205px;flex-shrink:0;background:#171c24;border-right:1px solid #2b3441;padding:24px 16px;display:flex;flex-direction:column;gap:10px}aside h2{margin:0 0 28px;font-size:23px}nav{display:flex;flex-direction:column;gap:10px}aside button{text-align:left;border:0;background:transparent}aside button.active{background:#293643;color:#a0ebca}footer{margin-top:auto;color:#8793a5}main{padding:30px;flex:1;min-width:0}header{display:flex;justify-content:space-between;align-items:center;gap:12px}h1{font-size:30px;margin:8px 0}p,small{color:#a0adbf}small{display:block;font-size:12px}h3{font-size:13px;color:#a0adbf;margin:25px 0 10px}.stats{display:grid;grid-template-columns:repeat(3,1fr);gap:12px;margin:22px 0}article,section,.empty{background:#191f29;border:1px solid #2b3441;border-radius:10px;padding:16px}article strong{font-size:28px;display:block;margin-top:8px}.green{color:#8ce0bd}.toolbar{display:flex;align-items:center;gap:8px;margin:12px 0}.toolbar input{flex:1;min-width:80px}input{background:#10151d;color:#e9edf4;border:1px solid #384455;border-radius:7px;padding:10px;width:100%}.service{display:flex;flex-wrap:wrap;gap:10px 14px;align-items:center;padding:13px 0;border-bottom:1px solid #2b3441}.service:last-child{border:0}.service.selected b{color:#a0ebca}.info{flex:1;min-width:0}.info small,.info code{overflow:hidden;text-overflow:ellipsis;white-space:nowrap;display:block;margin-top:5px}.info code{color:#b6c7d8;font-size:11px}.actions{display:flex;gap:8px;align-items:center;flex-shrink:0}.dot{width:9px;height:9px;background:#697586;border-radius:50%;flex-shrink:0}.dot.ready,.dot.running{background:#8ce0bd}.dot.starting,.dot.stopping{background:#f2c66d}.dot.failed{background:#ff8a8a}.status{width:88px;flex-shrink:0}.status small{margin-top:4px}.state.ready,.state.running{color:#8ce0bd}.state.starting,.state.stopping{color:#f2c66d}.state.failed{color:#ff8a8a}.port{width:56px;flex-shrink:0;font:13px ui-monospace,monospace;color:#8793a5}.port.live{color:#e9edf4}.slot{visibility:hidden}.toggle{min-width:66px}.visually-hidden{position:absolute;width:1px;height:1px;overflow:hidden;clip-path:inset(50%);white-space:nowrap}.empty{text-align:center;padding:48px 12px}.log{margin-top:20px;scroll-margin:20px}.log .toolbar{justify-content:space-between;margin-top:0}pre{background:#090d13;color:#c0d6c9;padding:16px;border-radius:8px;overflow:auto;max-height:330px;white-space:pre-wrap;overflow-wrap:anywhere;font:12px monospace}dialog{padding:0;border:0;background:transparent;color:inherit;width:min(520px,calc(100% - 40px));max-height:none;overflow:visible}dialog::backdrop{background:#0009}dialog:focus-visible{outline:none}form{background:#202733;border:1px solid #3c495a;border-radius:14px;padding:24px;width:100%;max-height:95vh;overflow:auto}form h2{margin-top:0}label{display:block;margin:14px 0}label input,label select{margin-top:6px}select{display:block;width:100%;padding:10px;background:#10151d;color:inherit;border:1px solid #384455;border-radius:7px;font:inherit}.failure{color:#ffc2c2;flex-basis:100%;margin:0 0 0 23px;font-size:12px}.folder{display:flex;gap:8px;align-items:end}.spacer{flex:1}.check{border-radius:8px;padding:10px 12px;margin:12px 0;font-size:13px}.check p{margin:0;color:inherit}.check code{display:block;margin-top:8px;padding:8px;background:#10151d;border-radius:6px;font:12px ui-monospace,monospace;color:#e9edf4;overflow-wrap:anywhere}.check .fixes{display:flex;flex-wrap:wrap;gap:8px;margin-top:10px}.check button{padding:6px 10px;font-size:13px}.check.error{background:#47272b;color:#ffc2c2}.check.warning{background:#43391f;color:#f6dfa6}.check.info{background:#1f2c3a;color:#bcd4ea}.note{background:#2f3a2a;color:#d9ecc4;padding:10px 12px;border-radius:8px;font-size:13px}.error{background:#47272b;color:#ffc2c2;padding:12px;border-radius:8px;white-space:pre-wrap;display:flex;justify-content:space-between;align-items:flex-start;gap:12px;margin:12px 0}@media(max-width:900px){aside{width:145px}main{padding:18px}.service{flex-wrap:wrap}.info{flex:1 1 0;min-width:160px}.actions{margin-left:auto}}
</style>
