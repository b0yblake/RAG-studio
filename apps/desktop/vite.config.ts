import react from '@vitejs/plugin-react';
import { defineConfig } from 'vitest/config';

// The window only ever loads these built files from inside rag-studio.exe:
// there is no dev server address in the app (ADR 0012).

// Source shared with the Web app, compiled here with this app's React.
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
    // WebView2 follows Microsoft Edge.
    target: 'edge120',
  },
  test: {
    environment: 'jsdom',
    include: ['src/**/*.test.{ts,tsx}'],
  },
});
