import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { App } from './App.tsx';
import type { DesktopClient, PairState, Uplink } from './client.ts';
import { SOURCES_POLL_MS } from './Sources.tsx';
import { binding, fakeClient, file, HUB, no, ok, overview, P1, source, sourcePreview, uplink } from './testFakes.ts';
import { FILE_STATES, LEFT_OUT, whyText } from './words.ts';

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const DIR = 'D:\\work\\kho';

async function open(over: Partial<DesktopClient> = {}) {
  const view = render(<App client={fakeClient(over)} />);
  await screen.findByTestId('hub-readiness').catch(() => null);
  fireEvent.click(screen.getByRole('tab', { name: 'Nguồn đồng bộ' }));
  await act(() => Promise.resolve());
  return view;
}

const click = async (id: string) => {
  fireEvent.click(screen.getByTestId(id));
  await act(() => Promise.resolve());
};
const type = (id: string, value: string) => {
  fireEvent.change(screen.getByTestId(id), { target: { value } });
};
const choices = () => screen.getAllByTestId<HTMLInputElement>('choice').map((box) => box.checked);

async function preview() {
  await click('add-source');
  type('source-dir', DIR);
  await click('source-preview');
}

describe('Thêm thư mục', () => {
  it('sends nothing until the last button, and then only what was chosen', async () => {
    const addSource = vi.fn(() => ok('s1'));
    const startSourcePairing = vi.fn(() => ok(null));
    const previewSource = vi.fn(() => ok(sourcePreview()));
    await open({ sources: () => ok([uplink()]), previewSource, addSource, startSourcePairing });
    await preview();
    expect(previewSource).toHaveBeenCalledWith('docs', DIR, null);
    expect(screen.getByTestId('nothing-sent')).toBeTruthy();
    expect(screen.getByTestId('choose-branch').textContent).toContain('main');
    expect(choices()).toEqual([true, true]);
    const left = screen.getByTestId('left-out').textContent;
    expect(left).toContain('.env');
    expect(left).toContain(LEFT_OUT['environment']);

    const second = screen.getAllByTestId('choice')[1];
    if (second === undefined) throw new Error('choice');
    fireEvent.click(second);
    await click('choose-confirm');
    expect(addSource).not.toHaveBeenCalled();
    expect(startSourcePairing).not.toHaveBeenCalled();

    await click('send');
    expect(addSource).toHaveBeenCalledTimes(1);
    expect(addSource).toHaveBeenCalledWith('u1', 'docs', DIR, null, {
      branch: 'main',
      files: ['docs/rag/payment.md'],
      instructions_read: false,
    });
    expect(screen.getByTestId('sources-note').textContent).toContain('theo dõi 1 file');
  });

  it('chooses no code by itself and asks to read what the repository tells agents', async () => {
    const addSource = vi.fn(() => ok('s1'));
    const code = sourcePreview({
      kind: 'code',
      files: [{ rel: 'src/pay.ts', path: 'src/pay.ts', size: 900 }],
      instructions: [{ rel: 'AGENTS.md', text: 'Không chia sẻ src/pricing.' }],
    });
    const previewSource = vi.fn(() => ok(code));
    await open({ sources: () => ok([uplink()]), previewSource, addSource });
    await click('add-source');
    fireEvent.click(screen.getByRole('radio', { name: /Mã nguồn/ }));
    type('source-dir', DIR);
    type('source-prefix', ' may-a ');
    await click('source-preview');
    expect(previewSource).toHaveBeenCalledWith('code', DIR, 'may-a');
    expect(choices()).toEqual([false]);
    expect(screen.getByTestId('instructions').textContent).toContain('Không chia sẻ src/pricing.');

    const confirm = screen.getByTestId<HTMLButtonElement>('choose-confirm');
    expect(confirm.disabled).toBe(true);
    fireEvent.click(screen.getByRole('button', { name: 'Chọn tất cả' }));
    expect(confirm.disabled).toBe(true);
    fireEvent.click(screen.getByTestId('instructions-read'));
    expect(confirm.disabled).toBe(false);
    await click('choose-confirm');
    await click('send');
    expect(addSource).toHaveBeenCalledWith('u1', 'code', DIR, 'may-a', {
      branch: 'main',
      files: ['src/pay.ts'],
      instructions_read: true,
    });
  });

  it('suggests what the chosen code uses only from an index that is there', async () => {
    const code = (graph: 'no_index' | 'ready') =>
      sourcePreview({
        kind: 'code',
        graph,
        files: ['src/pay.ts', 'src/db.ts'].map((rel) => ({ rel, path: rel, size: 9 })),
      });
    const relatedFiles = vi.fn(() =>
      ok({
        related: [{ rel: 'src/db.ts', used_by: ['PaymentService > close'] }],
        asked: 2,
        symbols: 5,
        outdated: true,
      }),
    );
    const previewSource = vi.fn(() => ok(code('no_index')));
    await open({ previewSource, relatedFiles });
    await click('add-source');
    fireEvent.click(screen.getByRole('radio', { name: /Mã nguồn/ }));
    type('source-dir', DIR);
    await click('source-preview');
    expect(screen.getByTestId('graph-state').textContent).toContain('không tự tạo');
    expect(screen.queryByTestId('related-ask')).toBeNull();

    previewSource.mockReturnValue(ok(code('ready')));
    await click('source-preview');
    const [first] = screen.getAllByTestId('choice');
    if (first === undefined) throw new Error('choice');
    fireEvent.click(first);
    expect(relatedFiles).not.toHaveBeenCalled();
    await click('related-ask');
    expect(relatedFiles).toHaveBeenCalledWith('D:\\work\\kho', 'docs/rag', ['src/pay.ts']);
    const told = screen.getByTestId('related').textContent;
    expect(told).toContain('PaymentService > close');
    expect(told).toContain('2/5');
    expect(told).toContain('cũ hơn');
    // A suggestion changes nothing until the person takes it.
    expect(choices()).toEqual([true, false]);
    fireEvent.click(screen.getByRole('button', { name: 'Chọn thêm src/db.ts' }));
    expect(choices()).toEqual([true, true]);
  });

  it('forgets a preview once the folder is changed', async () => {
    await open({ previewSource: () => ok(sourcePreview()) });
    await preview();
    expect(screen.getByTestId('choose')).toBeTruthy();
    type('source-dir', `${DIR}2`);
    expect(screen.queryByTestId('choose')).toBeNull();
  });

  it('says why a folder cannot be used', async () => {
    await open({ previewSource: () => no('folder_too_broad') });
    await preview();
    expect(screen.getByTestId('wizard-problem').textContent).toContain('không chọn cả ổ đĩa');
  });

  it('pairs a new project for drafts, and an AI connection is not offered', async () => {
    vi.useFakeTimers();
    let paired = false;
    const state = vi.fn(() => ok<PairState>(paired ? { state: 'done', binding_id: 'u2' } : { state: 'claiming' }));
    const startSourcePairing = vi.fn(() => ok(null));
    const startPairing = vi.fn(() => ok(null));
    const addSource = vi.fn(() => ok('s1'));
    render(
      <App
        client={fakeClient({
          overview: () => ok(overview({ bindings: [binding()] })),
          sources: () => ok(paired ? [uplink({ binding_id: 'u2', sources: [] })] : []),
          previewSource: () => ok(sourcePreview()),
          pairState: state,
          cancelPairing: () => ok(null),
          startPairing,
          startSourcePairing,
          addSource,
        })}
      />,
    );
    await act(() => vi.advanceTimersByTimeAsync(10));
    fireEvent.click(screen.getByRole('tab', { name: 'Nguồn đồng bộ' }));
    await act(() => vi.advanceTimersByTimeAsync(10));
    // Being connected to an AI made no source.
    expect(screen.getByTestId('no-sources')).toBeTruthy();
    await preview();
    await click('choose-confirm');
    expect(screen.queryByTestId('send')).toBeNull();
    expect(screen.queryByRole('radio')).toBeNull();

    type('pair-paste', `--hub ${HUB} --project ${P1} --device-name "A-PC"`);
    type('pair-code', 'ABCD-EFGH');
    await click('pair-start');
    expect(startSourcePairing).toHaveBeenCalledWith(HUB, P1, 'A-PC', 'ABCD-EFGH');
    expect(startPairing).not.toHaveBeenCalled();
    paired = true;
    await act(() => vi.advanceTimersByTimeAsync(1100));
    expect(addSource).not.toHaveBeenCalled();
    await click('send');
    expect(addSource).toHaveBeenCalledWith('u2', 'docs', DIR, null, expect.objectContaining({ branch: 'main' }));
  });
});

describe('Trạng thái nguồn', () => {
  const show = (item: Uplink, over: Partial<DesktopClient> = {}) => open({ sources: () => ok([item]), ...over });

  it('tells the file here, the draft and the published version apart', async () => {
    await show(
      uplink({
        sources: [
          source({
            files: [
              file({ rel: 'a.md', state: 'waiting', changed_here: true, draft: 'other', published: 'other' }),
              file({ rel: 'b.md', state: 'drafted', draft: 'same', published: 'other' }),
              file({ rel: 'c.md', state: 'published', draft: 'absent', published: 'same' }),
            ],
          }),
        ],
      }),
    );
    const cells = screen
      .getAllByTestId('source-file')
      .map((row) => within(row).getAllByRole('cell').map((cell) => cell.textContent));
    expect(cells).toEqual([
      ['Có thay đổi chưa gửi', 'Khác bản trên máy', 'Khác bản trên máy', FILE_STATES.waiting],
      ['Đã khớp lần gửi cuối', 'Giống bản trên máy', 'Khác bản trên máy', FILE_STATES.drafted],
      ['Đã khớp lần gửi cuối', 'Chưa có', 'Giống bản trên máy', FILE_STATES.published],
    ]);
  });

  it('leaves a conflict to the person', async () => {
    const decideSourceFile = vi.fn(() => ok(null));
    await show(
      uplink({ sources: [source({ files: [file({ rel: 'a.md', state: 'conflict', why: 'base_changed' })] })] }),
      { decideSourceFile },
    );
    const row = screen.getByTestId('source-file');
    expect(row.textContent).toContain(whyText('base_changed'));
    expect(decideSourceFile).not.toHaveBeenCalled();
    fireEvent.click(within(row).getByRole('button', { name: /Giữ bản trên Hub/ }));
    await act(() => Promise.resolve());
    expect(decideSourceFile).toHaveBeenLastCalledWith('s1', 'a.md', 'keep_hub');
    fireEvent.click(within(row).getByRole('button', { name: /thành nháp mới/ }));
    await act(() => Promise.resolve());
    expect(decideSourceFile).toHaveBeenLastCalledWith('s1', 'a.md', 'send_mine');
  });

  it('only suggests withdrawing a deleted file and offers no way to publish', async () => {
    await show(uplink({ sources: [source({ files: [file({ state: 'missing' })] })] }));
    expect(screen.getByTestId('source-file').textContent).toContain('nhờ quản trị project thu hồi');
    const names = screen.getAllByRole('button').map((button) => button.textContent);
    expect(names.filter((name) => /công bố|thu hồi/i.test(name))).toEqual([]);
  });

  it('stops on another branch and says which one it sends from', async () => {
    const reviewSource = vi.fn(() => ok(sourcePreview({ branch: 'thu-nghiem' })));
    const agreeSource = vi.fn(() => ok(null));
    await show(uplink({ sources: [source({ phase: 'held', reason: 'other_branch' } as never)] }), {
      reviewSource,
      agreeSource,
    });
    expect(screen.getByTestId('source-phase').textContent).toContain('nhánh main');
    await click('source-review');
    expect(agreeSource).not.toHaveBeenCalled();
    expect(choices()).toEqual([true, false]);
    await click('choose-confirm');
    expect(agreeSource).toHaveBeenCalledWith('s1', {
      branch: 'thu-nghiem',
      files: ['docs/rag/payment.md'],
      instructions_read: false,
    });
  });

  it('lists new files without sending them', async () => {
    await show(
      uplink({
        sources: [
          source({ new_files: [{ rel: 'docs/rag/moi.md', path: 'moi.md', size: 5, renamed_from: 'docs/rag/cu.md' }] }),
        ],
      }),
    );
    const listed = screen.getByTestId('new-files').textContent;
    expect(listed).toContain('chưa gửi');
    expect(listed).toContain('docs/rag/cu.md');
  });

  it('asks before disconnecting and says what the Hub does not know yet', async () => {
    const disconnectSource = vi.fn(() => ok(false));
    await show(uplink(), { disconnectSource });
    await click('disconnect');
    expect(disconnectSource).not.toHaveBeenCalled();
    await click('disconnect-confirm');
    expect(disconnectSource).toHaveBeenCalledWith('u1');
    expect(screen.getByTestId('sources-note').textContent).toContain('không gửi gì nữa');
  });

  it('shows a disconnected folder as stopped, not as a source', async () => {
    const abandonSource = vi.fn(() => ok(null));
    await show(uplink({ stopped: true }), { abandonSource });
    expect(screen.getByTestId('uplink-stopped')).toBeTruthy();
    expect(screen.queryByTestId('source')).toBeNull();
    await click('abandon');
    expect(abandonSource).toHaveBeenCalledWith('u1');
  });

  it('asks this machine again while the tab is open and not after', async () => {
    vi.useFakeTimers();
    const sources = vi.fn(() => ok([uplink()]));
    render(<App client={fakeClient({ sources })} />);
    await act(() => vi.advanceTimersByTimeAsync(10));
    expect(sources).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('tab', { name: 'Nguồn đồng bộ' }));
    await act(() => vi.advanceTimersByTimeAsync(2 * SOURCES_POLL_MS + 10));
    expect(sources).toHaveBeenCalledTimes(3);
    fireEvent.click(screen.getByRole('tab', { name: 'Tổng quan' }));
    await act(() => vi.advanceTimersByTimeAsync(3 * SOURCES_POLL_MS));
    expect(sources).toHaveBeenCalledTimes(3);
  });
});
