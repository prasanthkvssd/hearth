<script>
  import {onMount} from 'svelte';
  import {invoke} from '@tauri-apps/api/core';

  const tools = __DEVHUB_TOOLS__;
  let status = $state(null);
  let saving = $state(false);
  let readError = $state('');
  let saveError = $state('');
  let revision = 0;
  let accepting = $derived(status?.available && status?.enabled);
  let label = $derived(!status?.supported ? 'Unavailable on this platform'
    : !status.enabled ? 'Off'
    : !status.available ? 'Bridge unavailable'
    : status.active_calls ? 'Handling requests' : 'Ready for requests');

  async function refresh() {
    const current = ++revision;
    try {
      const next = await invoke('mcp_status');
      if (current === revision) {
        status = next;
        readError = '';
      }
    } catch (error) {
      if (current === revision) {
        status = null;
        readError = error?.message || String(error);
      }
    }
  }

  async function toggle() {
    if (!status || saving) return;
    saving = true;
    ++revision;
    saveError = '';
    try {
      await invoke('set_mcp_enabled', {enabled: !status.enabled});
    } catch (error) {
      saveError = error?.message || String(error);
    } finally {
      await refresh();
      saving = false;
    }
  }

  onMount(() => {
    refresh();
    const timer = setInterval(() => { if (!saving) refresh(); }, 1500);
    return () => { clearInterval(timer); ++revision; };
  });
</script>

<section aria-labelledby="access-heading">
  <div class="access-row">
    <div>
      <h2 id="access-heading">Agent access</h2>
      <div class="status" role="status">
        <span class="dot" class:online={accepting}></span>
        {status ? label : readError ? 'Status unavailable' : 'Checking…'}
      </div>
    </div>
    {#if status?.supported}
      <button type="button" role="switch" aria-checked={status.enabled}
        aria-label="Allow agent access" aria-describedby="access-help"
        class:on={status.enabled} disabled={saving} onclick={toggle}>
        <span></span>
      </button>
    {/if}
  </div>
  <p id="access-help">Turning this off blocks new calls from MCP clients and devhubctl. Running servers stay up.</p>
  {#if status?.supported}
    <dl class="activity">
      <div><dt>Calls in progress</dt><dd>{status.active_calls}</dd></div>
      <div><dt>Last tool call</dt><dd>
        {#if status.last_call}
          <code>{status.last_call.tool}</code> · {new Date(status.last_call.timestamp * 1000).toLocaleString()}
        {:else}None since launch{/if}
      </dd></div>
    </dl>
  {/if}
  {#if readError || saveError}<p class="error" role="alert">{saveError || readError}</p>{/if}
</section>

<section aria-labelledby="tools-heading">
  <h2 id="tools-heading">Tools</h2>
  <dl class="tools">
    {#each tools as tool (tool.name)}
      <div><dt><code>{tool.name}</code></dt><dd>{tool.description}</dd></div>
    {/each}
  </dl>
</section>

<style>
  section { max-width: 760px; margin-top: 16px; padding: 20px; background: #191f29; border: 1px solid #2b3441; border-radius: 10px; }
  h2 { margin: 0; font-size: 17px; }
  .access-row { display: flex; justify-content: space-between; align-items: center; gap: 12px; }
  .status { display: flex; align-items: center; gap: 8px; margin-top: 8px; }
  .dot { width: 9px; height: 9px; border-radius: 50%; background: #8793a5; }
  .online { background: #8ce0bd; }
  button { width: 42px; height: 24px; padding: 3px; border: 1px solid #617084; border-radius: 14px; background: #333e4d; cursor: pointer; }
  button span { display: block; width: 16px; height: 16px; border-radius: 50%; background: #e9edf4; }
  button.on { background: #8ce0bd; border-color: #8ce0bd; }
  button.on span { margin-left: auto; background: #10251d; }
  button:focus-visible { outline: 2px solid #b5d9ff; outline-offset: 4px; }
  button:disabled { opacity: .6; }
  p, dt, .tools dd { color: #aebaca; }
  p { line-height: 1.5; }
  dl, dd { margin: 0; }
  .activity { border-top: 1px solid #2b3441; padding-top: 12px; }
  dl div { display: grid; grid-template-columns: 150px 1fr; align-items: baseline; gap: 12px; margin: 6px 0; }
  .tools div { padding: 10px 0; }
  .tools div + div { border-top: 1px solid #2b3441; }
  .tools code { color: #e9edf4; }
  .tools dd { line-height: 1.45; }
  .error { color: #ffc2c2; }
  @media(max-width: 720px) { .tools div { grid-template-columns: 1fr; gap: 5px; } }
</style>
