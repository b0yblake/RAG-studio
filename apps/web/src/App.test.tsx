import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it } from 'vitest';

import { App } from './App.tsx';
import type { HubStatus } from './hub.ts';
import type { SessionClient, SessionState } from './session.ts';

const BUILD = { product: 'RAG Studio Hub', version: '9.8.7', api_version: 'v1', build_profile: 'debug' };

afterEach(cleanup);

function stubSession(state: SessionState = { kind: 'signed_out' }): SessionClient {
  return {
    load: () => Promise.resolve(state),
    signIn: () => Promise.resolve({ ok: false, code: 'invalid_credentials' }),
    signOut: () => Promise.resolve(),
  };
}

const SIGNED_OUT = stubSession();

describe('App', () => {
  it('shows the version and readiness reported by the Hub', async () => {
    render(<App session={SIGNED_OUT} load={() => Promise.resolve<HubStatus>({ kind: 'online', build: BUILD, readiness: { status: 'ready' } })} />);
    expect((await screen.findByTestId('hub-version')).textContent).toBe('9.8.7');
    expect(screen.getByTestId('hub-readiness').textContent).toBe('Sẵn sàng');
  });

  it('explains why the Hub is not ready', async () => {
    render(
      <App
        session={SIGNED_OUT}
        load={() =>
          Promise.resolve<HubStatus>({
            kind: 'online',
            build: BUILD,
            readiness: { status: 'not_ready', reason: 'db_unavailable' },
          })
        }
      />,
    );
    expect((await screen.findByTestId('hub-readiness')).textContent).toBe(
      'Chưa sẵn sàng: cơ sở dữ liệu chưa sẵn sàng',
    );
  });

  it('shows a disconnected state instead of data when offline', async () => {
    render(<App session={SIGNED_OUT} load={() => Promise.resolve<HubStatus>({ kind: 'offline' })} />);
    expect((await screen.findByRole('alert')).textContent).toContain('Không kết nối được Hub');
    expect(screen.queryByTestId('hub-version')).toBeNull();
  });

  it('checks again on request', async () => {
    let calls = 0;
    const load = (): Promise<HubStatus> => {
      calls += 1;
      return Promise.resolve(calls === 1 ? { kind: 'offline' } : { kind: 'online', build: BUILD, readiness: { status: 'ready' } });
    };
    render(<App session={SIGNED_OUT} load={load} />);
    await screen.findByRole('alert');
    fireEvent.click(screen.getByRole('button', { name: 'Kiểm tra lại' }));
    expect((await screen.findByTestId('hub-version')).textContent).toBe('9.8.7');
    expect(calls).toBe(2);
  });

  it('has no chat input and no ask button (PLAN 4.6)', async () => {
    render(<App session={SIGNED_OUT} load={() => Promise.resolve<HubStatus>({ kind: 'online', build: BUILD, readiness: { status: 'ready' } })} />);
    await screen.findByTestId('hub-version');
    await screen.findByTestId('login-form');
    // L02: the only text inputs are the sign-in fields, inside the login form.
    const loginForm = screen.getByTestId('login-form');
    for (const box of screen.queryAllByRole('textbox')) {
      expect(loginForm.contains(box)).toBe(true);
    }
    expect(document.querySelectorAll('textarea, [contenteditable]').length).toBe(0);
    for (const button of screen.getAllByRole('button')) {
      expect(button.textContent).not.toMatch(/chat|ask|hỏi/i);
    }
  });
});
