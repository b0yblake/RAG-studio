import react from '@vitejs/plugin-react';
import { defineConfig } from 'vitest/config';

// Development only: the Vite dev server forwards API calls to a local Hub.
// Production pages are served by rag-hub from `dist`, same origin, no Vite.
const DEV_HUB = 'http://127.0.0.1:8640';

// Source shared with the desktop app, compiled here with this app's React.
// (A file URL's path, without the slash before a Windows drive.)
const UI = decodeURIComponent(new URL('../../packages/ui/src/', import.meta.url).pathname).replace(/^\/([A-Za-z]:)/, '$1');

export default defineConfig({
  plugins: [react()],
  resolve: {
    alias: [
      { find: /^@rag-studio\/ui$/, replacement: `${UI}index.ts` },
      { find: /^@rag-studio\/ui\//, replacement: UI },
    ],
    dedupe: ['react', 'react-dom'],
  },
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    sourcemap: false,
  },
  server: {
    host: '127.0.0.1',
    strictPort: true,
    proxy: {
      '/api': DEV_HUB,
      '/healthz': DEV_HUB,
      '/readyz': DEV_HUB,
    },
  },
  test: {
    environment: 'jsdom',
    include: ['src/**/*.test.{ts,tsx}'],
  },
});
