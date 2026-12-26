import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it } from 'vitest';

import { App } from './App.tsx';
import type { HubStatus } from './hub.ts';
import type { SessionClient, SessionState } from './session.ts';
import { fakeClient, network, ok } from './testFakes.ts';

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

  it('switches a signed-in person between the library and AI connections', async () => {
    const signedIn = stubSession({
      kind: 'signed_in',
      user: { id: 'u1', login: 'editora', display_name: 'A', hub_operator: false },
      projects: [{ id: 'p1', name: 'Thanh toán', role: 'editor' }],
    });
    render(
      <App
        session={signedIn}
        load={() => Promise.resolve<HubStatus>({ kind: 'online', build: BUILD, readiness: { status: 'ready' } })}
        library={fakeClient()}
        connections={{
          issue: () => Promise.resolve(network()),
          pairing: () => Promise.resolve(network()),
          confirm: () => Promise.resolve(network()),
          cancel: () => Promise.resolve(network()),
          bindings: () => Promise.resolve(ok([])),
          revoke: () => Promise.resolve(network()),
          channels: () => Promise.resolve(network()),
          setChannels: () => Promise.resolve(network()),
          aiClients: () => Promise.resolve(network()),
          allowClient: () => Promise.resolve(network()),
        }}
      />,
    );
    const tabs = await screen.findAllByRole('tab');
    expect(tabs.map((tab) => tab.textContent)).toEqual(['Thư viện', 'Chỉ mục', 'Kết nối AI']);
    expect(screen.getByRole('heading', { name: 'Thư viện tài liệu' })).toBeTruthy();
    fireEvent.click(screen.getByRole('tab', { name: 'Kết nối AI' }));
    expect(await screen.findByRole('heading', { name: 'Kết nối AI' })).toBeTruthy();
    expect(screen.queryByRole('heading', { name: 'Thư viện tài liệu' })).toBeNull();
    expect(screen.getByRole('tab', { name: 'Kết nối AI' }).getAttribute('aria-selected')).toBe('true');
  });

  it('shows the model tab to Hub operators only', async () => {
    const operator = stubSession({
      kind: 'signed_in',
      user: { id: 'u0', login: 'operator', display_name: 'Op', hub_operator: true },
      projects: [],
    });
    render(
      <App
        session={operator}
        load={() => Promise.resolve<HubStatus>({ kind: 'online', build: BUILD, readiness: { status: 'ready' } })}
        library={fakeClient()}
        models={{
          list: () =>
            Promise.resolve(
              ok({
                models: [],
                loaded: { state: 'off', model_id: null, error_code: null, probe: null, modes: ['keyword'] },
                rerankers: [],
                reranking: {
                  state: 'off',
                  reranker_id: null,
                  error_code: null,
                  budget_ms: 2200,
                  questions: 0,
                  timeouts: 0,
                  busy: 0,
                  failures: 0,
                },
              }),
            ),
          publish: () => Promise.resolve(network()),
          retire: () => Promise.resolve(network()),
          publishReranker: () => Promise.resolve(network()),
          retireReranker: () => Promise.resolve(network()),
        }}
      />,
    );
    const tabs = await screen.findAllByRole('tab');
    expect(tabs.map((tab) => tab.textContent)).toEqual(['Thư viện', 'Chỉ mục', 'Kết nối AI', 'Model']);
    fireEvent.click(screen.getByRole('tab', { name: 'Model' }));
    expect(await screen.findByRole('heading', { name: 'Model embedding' })).toBeTruthy();
    expect((await screen.findByTestId('model-empty')).textContent).toBe('Chưa nhập model nào.');
  });

  it('shows how reads are doing to project admins only, for the projects they manage', async () => {
    const admin = stubSession({
      kind: 'signed_in',
      user: { id: 'u1', login: 'admina', display_name: 'A', hub_operator: false },
      projects: [
        { id: 'p1', name: 'Kho vận', role: 'editor' },
        { id: 'p2', name: 'Thanh toán', role: 'project_admin' },
      ],
    });
    const asked: string[] = [];
    render(
      <App
        session={admin}
        load={() => Promise.resolve<HubStatus>({ kind: 'online', build: BUILD, readiness: { status: 'ready' } })}
        library={fakeClient()}
        measurements={{
          read: (id) => {
            asked.push(id);
            return Promise.resolve(network());
          },
        }}
      />,
    );
    const tabs = await screen.findAllByRole('tab');
    expect(tabs.map((tab) => tab.textContent)).toEqual(['Thư viện', 'Chỉ mục', 'Kết nối AI', 'Đo lường']);
    fireEvent.click(screen.getByRole('tab', { name: 'Đo lường' }));
    await screen.findByTestId('measure-failed');
    const options = screen.getByTestId('measure-project').querySelectorAll('option');
    expect([...options].map((option) => option.textContent)).toEqual(['Thanh toán']);
    expect(asked).toEqual(['p2']);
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
