import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { tomeDevIssuesPlugin } from './dev-issues-plugin.mjs';

export default defineConfig({
  plugins: [svelte(), tomeDevIssuesPlugin()],
  server: {
    port: 5173,
    proxy: {
      '/api': {
        target: process.env.TOME_API_TARGET || 'http://127.0.0.1:8080',
        changeOrigin: true,
      },
    },
  },
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    sourcemap: false,
  },
});
