import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { App } from './App.tsx';
import type { DesktopClient, HubHealth, ProjectStatus, Result } from './client.ts';
import { binding, fakeClient, HUB, no, ok, ONLINE, overview, P2, status } from './testFakes.ts';

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const show = (over: Partial<DesktopClient> = {}, pollMs?: number) =>
  render(<App client={fakeClient(over)} {...(pollMs === undefined ? {} : { pollMs })} />);

describe('Tổng quan', () => {
  it('asks for a Hub first and invents nothing', async () => {
    const hubHealth = vi.fn(() => ok<HubHealth>(ONLINE));
    show({ overview: () => ok(overview({ hubs: [] })), hubHealth });
    expect(await screen.findByTestId('no-hub')).toBeTruthy();
    expect(hubHealth).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: 'Thêm Hub' }));
    expect(screen.getByTestId('hub-form')).toBeTruthy();
  });

  it('shows the health of the trusted Hub and opens the Web in the browser only', async () => {
    const openWeb = vi.fn(() => ok(null));
    const { container } = show({ openWeb });
    expect((await screen.findByTestId('hub-version')).textContent).toBe('9.8.7');
    expect(screen.getByTestId('hub-readiness').textContent).toBe('Sẵn sàng');
    fireEvent.click(screen.getByTestId('open-web'));
    expect(openWeb).toHaveBeenCalledWith(HUB);
    expect(container.querySelectorAll('iframe, a[href], textarea')).toHaveLength(0);
  });

  it('switches between projects of the same name without mixing their answers', async () => {
    const bindings = [binding(), binding({ binding_id: 'b2', project_id: P2, device_label: 'Laptop A2' })];
    const projectStatus = vi.fn((id: string) =>
      ok(status(id === 'b1' ? { documents: 3 } : { project_id: P2, documents: 8, fresh: false })),
    );
    show({ overview: () => ok(overview({ bindings })), projectStatus });
    expect((await screen.findByTestId('index-documents')).textContent).toBe('3');
    const select = screen.getByTestId<HTMLSelectElement>('project-select');
    const names = [...select.options].map((option) => option.textContent);
    expect(new Set(names).size).toBe(2);
    fireEvent.change(select, { target: { value: 'b2' } });
    // The first project's figures are gone before the second's arrive.
    expect(screen.queryByTestId('index-documents')).toBeNull();
    expect((await screen.findByTestId('index-documents')).textContent).toBe('8');
    expect(screen.getByTestId('project-id').textContent).toBe(P2);
    expect(screen.getByTestId('index-state').textContent).toContain('Đang chờ cập nhật');
  });

  it('drops a late answer to an earlier project', async () => {
    const bindings = [binding(), binding({ binding_id: 'b2', project_id: P2 })];
    let late: (value: Result<ProjectStatus>) => void = () => undefined;
    const projectStatus = (id: string) =>
      id === 'b1'
        ? new Promise<Result<ProjectStatus>>((resolve) => {
            late = resolve;
          })
        : ok(status({ documents: 8 }));
    show({ overview: () => ok(overview({ bindings })), projectStatus });
    fireEvent.change(await screen.findByTestId('project-select'), { target: { value: 'b2' } });
    expect((await screen.findByTestId('index-documents')).textContent).toBe('8');
    await act(async () => {
      late({ ok: true, value: status({ documents: 3 }) });
      await Promise.resolve();
    });
    expect(screen.getByTestId('index-documents').textContent).toBe('8');
  });

  it('replaces figures with the reason once the Hub or the right is gone', async () => {
    vi.useFakeTimers();
    let up = true;
    show(
      {
        overview: () => ok(overview({ bindings: [binding()] })),
        hubHealth: () =>
          ok<HubHealth>(up ? ONLINE : { kind: 'offline', problem: { code: 'hub_unreachable', message: 'x' } }),
        projectStatus: () => (up ? ok(status()) : no('credential_revoked')),
      },
      1000,
    );
    await act(() => vi.advanceTimersByTimeAsync(10));
    expect(screen.getByTestId('index-documents')).toBeTruthy();
    up = false;
    await act(() => vi.advanceTimersByTimeAsync(1000));
    expect(screen.queryByTestId('index-documents')).toBeNull();
    expect(screen.queryByTestId('hub-version')).toBeNull();
    expect(screen.getByTestId('project-problem').textContent).toContain('thu hồi');
    expect(screen.getByTestId('hub-problem').textContent).toContain('Không kết nối được Hub');
  });

  it('says so when the settings cannot be read', async () => {
    show({ overview: () => no('settings_damaged', 'C:\\x\\settings.json is damaged') });
    expect((await screen.findByTestId('app-problem')).textContent).toContain('settings.json');
  });
});

describe('Khu vực làm việc', () => {
  it('moves between the tabs with the arrow keys', async () => {
    show();
    await screen.findByTestId('hub-version');
    const tabs = screen.getAllByRole('tab');
    expect(tabs.map((tab) => tab.textContent)).toEqual(['Tổng quan', 'Kết nối AI', 'Nguồn đồng bộ', 'Cài đặt']);
    expect(tabs.map((tab) => tab.tabIndex)).toEqual([0, -1, -1, -1]);
    const [home, connections, , settings] = tabs;
    if (home === undefined || connections === undefined || settings === undefined) throw new Error('tabs');
    home.focus();
    fireEvent.keyDown(home, { key: 'ArrowRight' });
    expect(document.activeElement).toBe(connections);
    expect(connections.getAttribute('aria-selected')).toBe('true');
    fireEvent.keyDown(connections, { key: 'ArrowLeft' });
    fireEvent.keyDown(home, { key: 'ArrowLeft' });
    expect(document.activeElement).toBe(settings);
  });

  it('has no question box, chat or document editor on any tab', async () => {
    const { container } = show({ overview: () => ok(overview({ bindings: [binding()] })) });
    await screen.findByTestId('hub-version');
    for (const name of ['Tổng quan', 'Kết nối AI', 'Nguồn đồng bộ', 'Cài đặt']) {
      fireEvent.click(screen.getByRole('tab', { name }));
      expect(container.querySelectorAll('textarea, [contenteditable], iframe')).toHaveLength(0);
      expect(container.textContent).not.toMatch(/hỏi đáp|trò chuyện|chat với/i);
    }
  });
});
