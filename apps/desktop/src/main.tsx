import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';

import '@rag-studio/ui/styles.css';
import { App } from './App.tsx';
import { client } from './client.ts';
import './styles.css';

const container = document.getElementById('root');
if (container === null) {
  throw new Error('missing #root element');
}
createRoot(container).render(
  <StrictMode>
    <App client={client} />
  </StrictMode>,
);
