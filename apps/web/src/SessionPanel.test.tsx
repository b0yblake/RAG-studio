import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it } from 'vitest';

import type { SessionClient, SessionState, SignInResult } from './session.ts';
import { SessionPanel } from './SessionPanel.tsx';

afterEach(cleanup);

const USER = { id: 'u1', login: 'alice', display_name: 'Alice', hub_operator: false };

function client(states: SessionState[], signIn: SignInResult = { ok: true }) {
  const calls = { signIn: [] as [string, string][], signOut: 0 };
  let index = 0;
  const value: SessionClient = {
    load: () => Promise.resolve(states[Math.min(index++, states.length - 1)] ?? { kind: 'offline' }),
    signIn: (login, password) => {
      calls.signIn.push([login, password]);
      return Promise.resolve(signIn);
    },
    signOut: () => {
      calls.signOut += 1;
      return Promise.resolve();
    },
  };
  return { value, calls };
}

function fill(login: string, password: string) {
  fireEvent.change(screen.getByLabelText('Tên đăng nhập'), { target: { value: login } });
  fireEvent.change(screen.getByLabelText('Mật khẩu'), { target: { value: password } });
  fireEvent.click(screen.getByRole('button', { name: 'Đăng nhập' }));
}

describe('SessionPanel', () => {
  it('signs in and shows the user with the projects granted', async () => {
    const { value, calls } = client([
      { kind: 'signed_out' },
      { kind: 'signed_in', user: USER, projects: [{ id: 'p1', name: 'Kho A', role: 'editor' }] },
    ]);
    render(<SessionPanel client={value} />);
    await screen.findByTestId('login-form');
    fill('alice', 'secret passphrase 01');
    expect((await screen.findByTestId('session-user')).textContent).toContain('Alice (alice)');
    expect(screen.getByTestId('project-list').textContent).toBe('Kho A · Biên tập');
    expect(calls.signIn).toEqual([['alice', 'secret passphrase 01']]);
  });

  it('explains a refused sign-in and clears the password field', async () => {
    const { value } = client([{ kind: 'signed_out' }], { ok: false, code: 'invalid_credentials' });
    render(<SessionPanel client={value} />);
    await screen.findByTestId('login-form');
    fill('alice', 'wrong passphrase 99');
    expect((await screen.findByRole('alert')).textContent).toBe('Tên đăng nhập hoặc mật khẩu không đúng.');
    expect(screen.getByLabelText<HTMLInputElement>('Mật khẩu').value).toBe('');
  });

  it('signs out and returns to the sign-in form', async () => {
    const { value, calls } = client([
      { kind: 'signed_in', user: USER, projects: [] },
      { kind: 'signed_out' },
    ]);
    render(<SessionPanel client={value} />);
    expect((await screen.findByTestId('project-empty')).textContent).toContain('Chưa có project');
    fireEvent.click(screen.getByRole('button', { name: 'Đăng xuất' }));
    await screen.findByTestId('login-form');
    expect(calls.signOut).toBe(1);
  });

  it('has no chat, ask or answer controls (PLAN 4.6)', async () => {
    const { value } = client([{ kind: 'signed_in', user: USER, projects: [{ id: 'p1', name: 'Kho A', role: 'reader' }] }]);
    render(<SessionPanel client={value} />);
    await screen.findByTestId('session-user');
    expect(screen.queryAllByRole('textbox')).toHaveLength(0);
    for (const button of screen.getAllByRole('button')) {
      expect(button.textContent).not.toMatch(/chat|ask|hỏi|trả lời/i);
    }
  });
});
