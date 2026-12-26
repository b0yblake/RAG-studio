import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { App } from './App.tsx';
import type { DesktopClient, HubReport, Overview, PairState, Preview, Verified } from './client.ts';
import { binding, fakeClient, HUB, no, ok, ONLINE, overview, P1, P2 } from './testFakes.ts';
import { problemText, readPairCommand } from './words.ts';

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const DIR = 'C:\\work\\app';
const checked = (over: Partial<Verified> = {}): Verified => ({
  project_id: P1,
  channel: 'claude_cloud',
  tools: ['get_chunk', 'index_status', 'search_knowledge'],
  documents: 3,
  fresh: true,
  elapsed_ms: 900,
  ...over,
});
const preview = (over: Partial<Preview> = {}): Preview => ({
  dir: DIR,
  project_id: P1,
  channel: 'claude_cloud',
  scope: 'local',
  exe: 'C:\\app\\rag-mcp.exe',
  exe_exists: true,
  claude: 'C:\\claude.exe',
  command_line: 'claude mcp add --scope local --transport stdio rag-studio -- rag-mcp.exe --binding b1',
  ...over,
});

async function open(tab: string, over: Partial<DesktopClient> = {}) {
  const view = render(<App client={fakeClient(over)} />);
  await screen.findByTestId('hub-readiness').catch(() => null);
  fireEvent.click(screen.getByRole('tab', { name: tab }));
  return view;
}

const type = (id: string, value: string) => {
  fireEvent.change(screen.getByTestId(id), { target: { value } });
};
const click = async (id: string) => {
  fireEvent.click(screen.getByTestId(id));
  await act(() => Promise.resolve());
};

describe('Hub tin cậy', () => {
  const report: HubReport = { url: HUB, fingerprints: ['AA:BB'], health: ONLINE };

  it('shows the fingerprint before the person trusts a Hub', async () => {
    const trustHub = vi.fn(() => ok(report));
    await open('Cài đặt', { checkHub: () => ok(report), trustHub });
    type('hub-address', HUB);
    type('hub-ca', 'C:\\ca.pem');
    await click('hub-check');
    expect((await screen.findByTestId('hub-fingerprint')).textContent).toBe('AA:BB');
    expect(trustHub).not.toHaveBeenCalled();
    await click('hub-trust');
    expect(trustHub).toHaveBeenCalledWith(HUB, 'C:\\ca.pem');
    expect(await screen.findByTestId('hub-added')).toBeTruthy();
  });

  it('offers no way around a certificate this machine does not trust', async () => {
    const health = { kind: 'offline', problem: { code: 'tls_failed', message: 'x' } } as const;
    await open('Cài đặt', { checkHub: () => ok({ ...report, fingerprints: [], health }) });
    type('hub-address', HUB);
    await click('hub-check');
    expect((await screen.findByTestId('hub-form-problem')).textContent).toContain('không tin chứng chỉ');
    expect(screen.queryByTestId('hub-trust')).toBeNull();
  });

  it('forgets what was checked once the address changes', async () => {
    await open('Cài đặt', { checkHub: () => ok(report) });
    type('hub-address', HUB);
    await click('hub-check');
    expect(await screen.findByTestId('hub-trust')).toBeTruthy();
    type('hub-address', 'https://other.lab');
    expect(screen.queryByTestId('hub-trust')).toBeNull();
  });
});

describe('Kết nối AI', () => {
  it('says what a check proved and leaves Claude Code unverified', async () => {
    const folders = [
      { dir: DIR, name: 'rag-studio', exists: true },
      { dir: 'C:\\gone', name: 'rag-studio', exists: false },
    ];
    const verifyFolder = vi.fn(() => ok(checked()));
    await open('Kết nối AI', { overview: () => ok(overview({ bindings: [binding({ folders })] })), verifyFolder });
    const [first, second] = screen.getAllByTestId('connected-folder');
    if (first === undefined || second === undefined) throw new Error('folders');
    expect(within(first).getByTestId('check-state').textContent).toBe('Chưa xác minh');
    expect(within(second).getByRole<HTMLButtonElement>('button', { name: /Kiểm tra/ }).disabled).toBe(true);
    fireEvent.click(within(first).getByRole('button', { name: /Kiểm tra/ }));
    expect(await within(first).findByText(/đúng project, 3 công cụ chỉ đọc/)).toBeTruthy();
    expect(verifyFolder).toHaveBeenCalledWith('b1', DIR);
    expect(within(second).getByTestId('check-state').textContent).toBe('Chưa xác minh');
    expect(screen.getByTestId('claude-state').textContent).toContain('không biết Claude Code đã gọi kho');
    expect(screen.getByTestId('chatgpt-summary').textContent).toContain('Chưa hỗ trợ');
  });

  it('revokes only after a second question and tells what happened', async () => {
    const revoke = vi.fn(() => ok({ hub: 'revoked' }));
    let bindings = [binding(), binding({ binding_id: 'b2', project_id: P2 })];
    await open('Kết nối AI', { overview: () => ok(overview({ bindings })), revoke });
    const card = screen.getAllByTestId('connection')[0];
    if (card === undefined) throw new Error('card');
    fireEvent.click(within(card).getByTestId('revoke'));
    expect(revoke).not.toHaveBeenCalled();
    bindings = bindings.slice(1);
    fireEvent.click(within(card).getByTestId('revoke-confirm'));
    expect((await screen.findByTestId('connections-note')).textContent).toContain('thu hồi');
    expect(revoke).toHaveBeenCalledWith('b1');
    expect(screen.getAllByTestId('connection')).toHaveLength(1);
  });

  it('keeps a connection on the list when the Hub could not revoke it', async () => {
    await open('Kết nối AI', {
      overview: () => ok(overview({ bindings: [binding()] })),
      revoke: () => no('hub_unreachable'),
    });
    await click('revoke');
    await click('revoke-confirm');
    expect((await screen.findByTestId('connection-problem')).textContent).toContain('Không kết nối được Hub');
    expect(screen.getAllByTestId('connection')).toHaveLength(1);
  });
});

describe('Thêm kết nối', () => {
  it('pairs, previews, connects and checks one folder of the right project', async () => {
    let state: Overview = overview();
    let pair: PairState = { state: 'waiting', device_label: 'Laptop A', channel: 'claude_cloud' };
    const calls: string[] = [];
    const note = <T,>(text: string, value: T) => {
      calls.push(text);
      return ok(value);
    };
    await open('Kết nối AI', {
      overview: () => ok(state),
      startPairing: (hub, project, device, code) => note(`pair ${hub} ${project} ${device} ${code}`, null),
      pairState: () => ok(pair),
      cancelPairing: () => note('put away', null),
      previewFolder: (id, dir, name) => note(`preview ${id} ${dir} ${name}`, preview()),
      connectFolder: (id, dir, name) => note(`connect ${id} ${dir} ${name}`, { status: 'connected', dir }),
      verifyFolder: (id, dir) => note(`verify ${id} ${dir}`, checked()),
    });
    await click('add-connection');
    await click('wizard-next');
    await click('wizard-next');
    expect(screen.getByTestId<HTMLInputElement>('pair-device').value).toBe('A-PC');
    type('pair-paste', `rag-bridge pair --hub ${HUB} --project ${P1} --device-name "Laptop A"`);
    expect(screen.getByTestId<HTMLInputElement>('pair-project').value).toBe(P1);
    type('pair-code', 'ABCDE-12345');
    vi.useFakeTimers();
    await click('pair-start');
    await act(() => vi.advanceTimersByTimeAsync(1000));
    expect(screen.getByTestId('pair-waiting').textContent).toContain('Xác nhận thiết bị');
    state = overview({ bindings: [binding()] });
    pair = { state: 'done', binding_id: 'b1' };
    await act(() => vi.advanceTimersByTimeAsync(1000));
    vi.useRealTimers();

    expect(screen.getByTestId('folder-project').textContent).toContain(P1.slice(0, 8));
    expect(document.activeElement?.id).toBe('wizard-heading');
    type('folder-dir', DIR);
    expect(screen.queryByTestId('folder-connect')).toBeNull();
    await click('folder-preview');
    expect((await screen.findByTestId('preview-command')).textContent).toContain('--scope local');
    await click('folder-connect');
    expect((await screen.findByTestId('check-state')).textContent).toContain('đúng project');
    expect(screen.getByTestId('claude-unverified').textContent).toContain('chưa xác minh');
    expect(calls).toEqual([
      `pair ${HUB} ${P1} Laptop A ABCDE-12345`,
      'put away',
      `preview b1 ${DIR} rag-studio`,
      `connect b1 ${DIR} rag-studio`,
      `verify b1 ${DIR}`,
    ]);
    // The code is not left on the page.
    expect(document.body.innerHTML).not.toContain('ABCDE-12345');
  });

  it('reuses a project this machine already reads, without a new code', async () => {
    const startPairing = vi.fn(() => ok(null));
    await open('Kết nối AI', {
      overview: () => ok(overview({ bindings: [binding(), binding({ binding_id: 'b9', channel: 'internal' })] })),
      startPairing,
    });
    await click('add-connection');
    await click('wizard-next');
    await click('wizard-next');
    // The internal one is not for Claude Code.
    expect(screen.getAllByRole('radio')).toHaveLength(2);
    await click('wizard-next');
    expect(await screen.findByTestId('folder-dir')).toBeTruthy();
    expect(startPairing).not.toHaveBeenCalled();
  });

  it('shows a command to run by hand when no Claude Code CLI is there', async () => {
    const manual = 'claude mcp add --scope local';
    await open('Kết nối AI', {
      overview: () => ok(overview({ bindings: [binding()], claude_found: false })),
      previewFolder: () => ok(preview({ claude: null })),
      connectFolder: () => ok({ status: 'folder_approved', dir: DIR, command_line: manual }),
      verifyFolder: () => ok(checked()),
    });
    await click('add-connection');
    await click('wizard-next');
    await click('wizard-next');
    await click('wizard-next');
    type('folder-dir', DIR);
    await click('folder-preview');
    expect((await screen.findByTestId('folder-connect')).textContent).toBe('Cho phép thư mục này');
    await click('folder-connect');
    expect((await screen.findByTestId('manual-command')).textContent).toBe(manual);
  });

  it('gives a waiting pairing up when the person leaves', async () => {
    const cancelPairing = vi.fn(() => ok(null));
    await open('Kết nối AI', { startPairing: () => ok(null), pairState: () => ok({ state: 'claiming' }), cancelPairing });
    await click('add-connection');
    await click('wizard-next');
    await click('wizard-next');
    type('pair-project', P1);
    type('pair-code', 'ABCDE-12345');
    await click('pair-start');
    expect(screen.getByTestId('pair-waiting')).toBeTruthy();
    fireEvent.click(screen.getByRole('tab', { name: 'Tổng quan' }));
    expect(cancelPairing).toHaveBeenCalledTimes(1);
  });

  it('keeps ChatGPT apart: conditions, no folder, no key, never "connected"', async () => {
    const { container } = await open('Kết nối AI', {
      chatgptState: () => ok({ state: 'on', resource: `${HUB}/mcp/projects/${P1}` }),
    });
    await click('add-connection');
    await click('wizard-next');
    fireEvent.click(screen.getByRole('radio', { name: /ChatGPT/ }));
    await click('wizard-next');
    expect(screen.getByTestId('chatgpt-state').textContent).toContain('chưa xác minh');
    expect(screen.getByTestId('chatgpt-conditions').querySelectorAll('li')).toHaveLength(6);
    expect([...container.querySelectorAll('input')].map((input) => input.dataset['testid'])).toEqual(['chatgpt-project']);
    type('chatgpt-project', P1);
    await click('chatgpt-ask');
    expect((await screen.findByTestId('chatgpt-hub')).textContent).toContain('chưa có nghĩa là ChatGPT dùng được');
  });
});

describe('words', () => {
  it('reads the command of the pairing page', () => {
    expect(readPairCommand(`rag-bridge pair --hub ${HUB} --project ${P1} --device-name "Laptop của A"`)).toEqual({
      hub: HUB,
      project: P1,
      device: 'Laptop của A',
    });
    expect(readPairCommand('hello')).toEqual({});
  });

  it('has a sentence for a known code and shows an unknown one', () => {
    expect(problemText({ code: 'tls_failed', message: 'rustls: UnknownIssuer' })).not.toContain('rustls');
    expect(problemText({ code: 'brand_new', message: 'details' })).toContain('brand_new');
  });
});
