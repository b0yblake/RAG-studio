import { type ReactNode, type SyntheticEvent, useCallback, useEffect, useState } from 'react';

import type { ProjectRole, ProjectSummary, SessionClient, SessionState, SessionUser } from './session.ts';

const ROLE_LABELS: Readonly<Record<ProjectRole, string>> = {
  project_admin: 'Quản trị project',
  editor: 'Biên tập',
  reader: 'Đọc',
};

const SIGN_IN_ERRORS: Readonly<Record<string, string>> = {
  invalid_credentials: 'Tên đăng nhập hoặc mật khẩu không đúng.',
  rate_limited: 'Thử quá nhiều lần. Hãy thử lại sau ít phút.',
};

type ViewState = { kind: 'loading' } | SessionState;

export interface SessionPanelProps {
  client: SessionClient;
  /**
   * What to show while signed in (the library). It is unmounted on sign-out
   * or when the session ends, which drops everything it showed.
   */
  renderSignedIn?: (projects: ProjectSummary[], reload: () => void, user: SessionUser) => ReactNode;
}

export function SessionPanel({ client, renderSignedIn }: SessionPanelProps) {
  const [state, setState] = useState<ViewState>({ kind: 'loading' });
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const reload = useCallback(async () => {
    setState(await client.load());
  }, [client]);

  const refresh = useCallback(() => {
    void reload();
  }, [reload]);

  useEffect(() => {
    let active = true;
    void client.load().then((next) => {
      if (active) setState(next);
    });
    return () => {
      active = false;
    };
  }, [client]);

  const onSubmit = async (event: SyntheticEvent<HTMLFormElement>) => {
    event.preventDefault();
    const form = event.currentTarget;
    const data = new FormData(form);
    const text = (name: string) => {
      const value = data.get(name);
      return typeof value === 'string' ? value : '';
    };
    const login = text('login');
    const password = text('password');
    setBusy(true);
    setError(null);
    const result = await client.signIn(login, password);
    // The password never stays in the page after an attempt.
    const passwordField = form.elements.namedItem('password');
    if (passwordField instanceof HTMLInputElement) passwordField.value = '';
    setBusy(false);
    if (result.ok) {
      await reload();
    } else {
      setError(SIGN_IN_ERRORS[result.code] ?? 'Không đăng nhập được. Hãy kiểm tra kết nối tới Hub.');
    }
  };

  const onSignOut = async () => {
    setBusy(true);
    await client.signOut();
    setBusy(false);
    await reload();
  };

  return (
    <>
    <section className="card" aria-labelledby="session-heading">
      <h2 id="session-heading">Tài khoản</h2>
      {state.kind === 'loading' && <p role="status">Đang kiểm tra phiên…</p>}
      {state.kind === 'offline' && (
        <p role="alert" className="offline">
          Không đọc được phiên đăng nhập từ Hub.
        </p>
      )}
      {state.kind === 'signed_out' && (
        <form data-testid="login-form" onSubmit={(event) => void onSubmit(event)}>
          <label>
            Tên đăng nhập
            <input name="login" autoComplete="username" required maxLength={64} />
          </label>
          <label>
            Mật khẩu
            <input name="password" type="password" autoComplete="current-password" required maxLength={128} />
          </label>
          {error !== null && (
            <p role="alert" className="offline">
              {error}
            </p>
          )}
          <button type="submit" disabled={busy}>
            Đăng nhập
          </button>
        </form>
      )}
      {state.kind === 'signed_in' && (
        <>
          <p data-testid="session-user">
            Đã đăng nhập: {state.user.display_name} ({state.user.login})
            {state.user.hub_operator && ' · vận hành Hub'}
          </p>
          <h3>Project được cấp quyền</h3>
          {state.projects.length === 0 ? (
            <p data-testid="project-empty">Chưa có project nào được cấp quyền.</p>
          ) : (
            <ul data-testid="project-list">
              {state.projects.map((project) => (
                <li key={project.id}>
                  {project.name} · {ROLE_LABELS[project.role]}
                </li>
              ))}
            </ul>
          )}
          <button type="button" onClick={() => void onSignOut()} disabled={busy}>
            Đăng xuất
          </button>
        </>
      )}
    </section>
    {state.kind === 'signed_in' && renderSignedIn?.(state.projects, refresh, state.user)}
    </>
  );
}
