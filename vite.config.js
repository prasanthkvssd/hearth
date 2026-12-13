import {createRequire} from 'node:module';
import {defineConfig} from 'vite';
import {svelte} from '@sveltejs/vite-plugin-svelte';

const {tools} = createRequire(import.meta.url)('./bin/devhubctl.cjs');

export default defineConfig({
  plugins: [svelte()],
  define: {
    __DEVHUB_TOOLS__: JSON.stringify(tools.map(({name, description}) => ({name, description}))),
  },
  server: {port: 1420, strictPort: true, host: '127.0.0.1'},
});
