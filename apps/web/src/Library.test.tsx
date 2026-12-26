import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { Library, fold, statusOf } from './Library.tsx';
import type { LibraryData, ListResult } from './libraryApi.ts';
import type { ProjectSummary } from './session.ts';
import { deferred, draft, err, fakeClient, fakeKnowledge, job, lib, ok, report, revision, row, setVisibility } from './testFakes.ts';

const P1: ProjectSummary = { id: 'p1', name: 'Thanh toán', role: 'reader' };
const P2: ProjectSummary = { id: 'p2', name: 'Thanh toán', role: 'editor' };
const POLL = 25;
const scrolled = vi.fn();

beforeEach(() => {
  setVisibility('visible');
  Element.prototype.scrollIntoView = scrolled;
});
afterEach(cleanup);

/** A Hub that serves `state.library` with an ETag and 304 when unchanged. */
function servedBy(state: { library: LibraryData | null; version: number; down?: boolean; gone?: boolean }) {
  const seen: (string | null | undefined)[] = [];
  const kinds: ListResult['kind'][] = [];
  const answer = (etag: string | null | undefined): ListResult => {
    if (state.down === true) return { kind: 'offline' };
    if (state.gone === true || state.library === null) return { kind: 'gone' };
    const current = `v${String(state.version)}`;
    if (etag === current) return { kind: 'unchanged' };
    return { kind: 'ok', library: state.library, etag: current };
  };
  const list = (_project: string, etag?: string | null): Promise<ListResult> => {
    const result = answer(etag);
    seen.push(etag);
    kinds.push(result.kind);
    return Promise.resolve(result);
  };
  return { list, seen, kinds };
}

const paths = () => screen.queryAllByTestId('document-row').map((tr) => tr.getAttribute('data-path'));

describe('Library', () => {
  it('shows a reader the documents, revisions and authors, and no write action', async () => {
    const client = fakeClient({
      list: () => Promise.resolve({ kind: 'ok', library: lib('p1', [row({ id: 'd1', path: 'business/payment.md' })]), etag: 'v1' }),
    });
    render(<Library client={client} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} onProjectLost={vi.fn()} />);
    const table = await screen.findByTestId('document-table');
    expect(paths()).toEqual(['business/payment.md']);
    expect(within(table).getByTestId('row-revision').textContent).toBe('rev-d1-1');
    expect(table.textContent).toContain('Biên tập A');
    expect(table.textContent).toContain('2026-12-19 10:00 UTC');
    expect(screen.getByTestId('library-role').textContent).toContain('Đọc');
    expect(screen.queryByRole('button', { name: 'Sửa' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Tạo tài liệu' })).toBeNull();
    expect(screen.getByRole('button', { name: 'Xem' })).toBeTruthy();
  });

  it('shows an editor the actions the Hub allows, row by row', async () => {
    const client = fakeClient({
      list: () =>
        Promise.resolve({
          kind: 'ok',
          etag: 'v1',
          library: lib(
            'p2',
            [
              row({ id: 'd1', path: 'a.md', can_write: true }),
              row({ id: 'd2', path: 'secret.md', restricted: true, can_write: false }),
              row({ id: 'd3', path: 'draft.md', head: null, can_write: true }),
            ],
            { role: 'editor', can_create: true },
          ),
        }),
    });
    render(<Library client={client} projects={[P2]} pollMs={POLL} onSessionLost={vi.fn()} onProjectLost={vi.fn()} />);
    await screen.findByTestId('document-table');
    expect(screen.getAllByRole('button', { name: 'Sửa' })).toHaveLength(2);
    expect(screen.getByRole('button', { name: 'Tạo tài liệu' })).toBeTruthy();
    const rows = screen.getAllByTestId('document-row');
    expect(within(rows[1] as HTMLElement).queryByRole('button', { name: 'Sửa' })).toBeNull();
    expect(within(rows[1] as HTMLElement).getByText('Hạn chế')).toBeTruthy();
    expect(within(rows[2] as HTMLElement).getByTestId('row-status').textContent).toBe('Nháp, chưa công bố');
    expect(within(rows[2] as HTMLElement).queryByRole('button', { name: 'Xem' })).toBeNull();
  });

  it('never shows a late reply for the project the user just left', async () => {
    const slow = deferred<ListResult>();
    const client = fakeClient({
      list: (project) =>
        project === 'p1'
          ? slow.promise
          : Promise.resolve({ kind: 'ok', library: lib('p2', [row({ id: 'b', path: 'p2/b.md' })]), etag: 'v1' }),
    });
    render(<Library client={client} projects={[P1, P2]} pollMs={POLL} onSessionLost={vi.fn()} onProjectLost={vi.fn()} />);
    expect(screen.getByTestId('project-library').getAttribute('data-project')).toBe('p1');
    fireEvent.change(screen.getByTestId('project-select'), { target: { value: 'p2' } });
    await screen.findByTestId('document-table');
    expect(paths()).toEqual(['p2/b.md']);
    await act(async () => {
      slow.resolve({ kind: 'ok', library: lib('p1', [row({ id: 'a', path: 'p1/a.md' })]), etag: 'v9' });
      await new Promise((done) => setTimeout(done, POLL * 3));
    });
    expect(paths()).toEqual(['p2/b.md']);
    expect(screen.getByTestId('project-library').getAttribute('data-project')).toBe('p2');
  });

  it('picks up a publication on the next poll and reopens the document and the search', async () => {
    const v1 = row({ id: 'd1', path: 'business/payment.md' });
    const state = { library: lib('p1', [v1]), version: 1 };
    const served = servedBy(state);
    const content = { text: '# Đối soát\nALPHA731 xử lý sau 24 giờ.\n' };
    const open = vi.fn((_p: string, id: string) =>
      Promise.resolve(ok({ document: state.library.documents.find((d) => d.id === id) ?? v1, content: content.text })),
    );
    const search = vi.fn(() =>
      Promise.resolve(
        ok({
          snapshot: `s${String(state.version)}`,
          warnings: [],
          hits: [
            {
              doc_id: 'd1',
              revision: state.library.documents[0]?.head?.revision_id ?? '',
              path: 'business/payment.md',
              heading: 'Đối soát',
              line_start: 2,
              line_end: 2,
              excerpt: content.text.split('\n')[1] ?? '',
            },
          ],
        }),
      ),
    );
    const client = fakeClient({ list: served.list, open, search });
    render(<Library client={client} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} onProjectLost={vi.fn()} />);
    await screen.findByTestId('document-table');

    fireEvent.change(screen.getByLabelText('Tìm trong nội dung thư viện'), { target: { value: 'ALPHA731' } });
    fireEvent.click(screen.getByRole('button', { name: 'Tìm' }));
    fireEvent.click(await screen.findByRole('button', { name: 'business/payment.md:2–2' }));
    const viewer = await screen.findByTestId('viewer');
    const marked = viewer.querySelector('li.hit');
    expect(marked?.getAttribute('data-line')).toBe('2');
    expect(marked?.textContent).toContain('24 giờ');
    expect(scrolled).toHaveBeenCalled();

    // Unchanged library: polls get 304, nothing is fetched again.
    const opens = open.mock.calls.length;
    const searches = search.mock.calls.length;
    await act(() => new Promise((done) => setTimeout(done, POLL * 4)));
    expect(served.seen.filter((etag) => etag === 'v1').length).toBeGreaterThan(1);
    expect(open.mock.calls.length).toBe(opens);
    expect(search.mock.calls.length).toBe(searches);

    // A publishes 48 giờ: the row, the open document and the search follow.
    content.text = '# Đối soát\nALPHA731 xử lý sau 48 giờ.\n';
    state.library = lib('p1', [row({ id: 'd1', path: 'business/payment.md', etag: 'etag-d1-2', head: { revision_id: 'rev-d1-2-bbbbbbbb', author_id: 'u-a', size: 11, published_at: '2026-12-19T11:00:00.000Z', source: 'web', git: null, restored_from: null } })]);
    state.version = 2;
    await waitFor(() => {
      expect(screen.getByTestId('row-revision').textContent).toBe('rev-d1-2');
    });
    await waitFor(() => {
      expect(screen.getByTestId('viewer').textContent).toContain('48 giờ');
    });
    await waitFor(() => {
      expect(screen.getByTestId('search-results').textContent).toContain('48 giờ');
    });
    // The passage was cited from the old revision: the reader is told.
    expect(screen.getByTestId('viewer-moved')).toBeTruthy();
  });

  it('says when a search ran without the model or the reranker, and nothing for other codes', async () => {
    const state = { library: lib('p1', [row({ id: 'd1', path: 'a.md' })]), version: 1 };
    const search = () =>
      Promise.resolve(ok({ snapshot: 's1', warnings: ['rerank_timeout', 'group_truncated', 'constructor'], hits: [] }));
    const client = fakeClient({ list: servedBy(state).list, search });
    render(<Library client={client} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} onProjectLost={vi.fn()} />);
    await screen.findByTestId('document-table');
    fireEvent.change(screen.getByLabelText('Tìm trong nội dung thư viện'), { target: { value: 'ALPHA731' } });
    fireEvent.click(screen.getByRole('button', { name: 'Tìm' }));
    const notes = await screen.findAllByTestId('search-note');
    expect(notes.map((note) => note.textContent)).toEqual([
      'Xếp hạng lại quá lâu nên kết quả giữ thứ tự ban đầu. Có thể tìm lại sau ít giây.',
    ]);
  });

  it.each([
    [503, 'search_busy', 'Hub đang bận trả lời nhiều người nên chưa tìm được. Hãy tìm lại sau ít giây.'],
    [504, 'search_timeout', 'Lượt tìm này quá lâu nên Hub đã dừng. Hãy tìm lại, hoặc dùng câu ngắn hơn.'],
    [429, 'rate_limited', 'Bạn tìm quá nhanh hoặc còn nhiều lượt tìm chưa xong. Hãy chờ ít giây rồi tìm lại.'],
    [500, 'constructor', 'Không tìm được (constructor).'],
  ])('a search answered %i %s is an error, never an empty library', async (status, code, text) => {
    const state = { library: lib('p1', [row({ id: 'd1', path: 'a.md' })]), version: 1 };
    const search = () => Promise.resolve(err<never>(status, code));
    const client = fakeClient({ list: servedBy(state).list, search });
    render(<Library client={client} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} onProjectLost={vi.fn()} />);
    await screen.findByTestId('document-table');
    fireEvent.change(screen.getByLabelText('Tìm trong nội dung thư viện'), { target: { value: 'ALPHA731' } });
    fireEvent.click(screen.getByRole('button', { name: 'Tìm' }));
    expect((await screen.findByRole('alert')).textContent).toBe(text);
    expect(screen.queryByTestId('search-empty')).toBeNull();
  });

  it('stops polling while the tab is hidden and asks again when it shows', async () => {
    const state = { library: lib('p1', [row({ id: 'd1', path: 'a.md' })]), version: 1 };
    const served = servedBy(state);
    render(<Library client={fakeClient({ list: served.list })} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} onProjectLost={vi.fn()} />);
    await screen.findByTestId('document-table');
    act(() => {
      setVisibility('hidden');
    });
    const before = served.seen.length;
    await act(() => new Promise((done) => setTimeout(done, POLL * 4)));
    expect(served.seen.length).toBe(before);
    act(() => {
      setVisibility('visible');
    });
    await waitFor(() => {
      expect(served.seen.length).toBeGreaterThan(before);
    });
  });

  it('hides library data while the Hub is unreachable and takes everything again after', async () => {
    const state = { library: lib('p1', [row({ id: 'd1', path: 'a.md' })]), version: 1, down: false };
    const served = servedBy(state);
    render(<Library client={fakeClient({ list: served.list })} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} onProjectLost={vi.fn()} />);
    await screen.findByTestId('document-table');
    state.down = true;
    await screen.findByTestId('library-offline');
    expect(screen.queryByTestId('document-table')).toBeNull();
    state.down = false;
    await screen.findByTestId('document-table');
    // The first poll after the gap carries no ETag: a full reload.
    const gap = served.kinds.lastIndexOf('offline');
    expect(gap).toBeGreaterThan(0);
    expect(served.seen[gap + 1]).toBeNull();
    expect(served.kinds[gap + 1]).toBe('ok');
  });

  it('clears the project when access is lost and the session when it ends', async () => {
    const state = { library: lib('p1', [row({ id: 'd1', path: 'a.md' })]), version: 1, gone: false };
    const served = servedBy(state);
    const onProjectLost = vi.fn();
    const { rerender } = render(
      <Library client={fakeClient({ list: served.list })} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} onProjectLost={onProjectLost} />,
    );
    await screen.findByTestId('document-table');
    state.gone = true;
    await screen.findByTestId('library-gone');
    expect(screen.queryByTestId('document-table')).toBeNull();
    expect(onProjectLost).toHaveBeenCalled();
    rerender(<Library client={fakeClient({ list: served.list })} projects={[]} pollMs={POLL} onSessionLost={vi.fn()} onProjectLost={onProjectLost} />);
    expect(screen.getByTestId('library-no-project')).toBeTruthy();

    const onSessionLost = vi.fn();
    cleanup();
    render(
      <Library
        client={fakeClient({ list: () => Promise.resolve({ kind: 'signed_out' }) })}
        projects={[P1]}
        pollMs={POLL}
        onSessionLost={onSessionLost}
        onProjectLost={vi.fn()}
      />,
    );
    await waitFor(() => {
      expect(onSessionLost).toHaveBeenCalled();
    });
  });

  it('filters by name without accents or case', async () => {
    const client = fakeClient({
      list: () =>
        Promise.resolve({
          kind: 'ok',
          etag: 'v1',
          library: lib('p1', [row({ id: 'd1', path: 'nghiệp-vụ/Đối-soát.md' }), row({ id: 'd2', path: 'khac/khac.md' })]),
        }),
    });
    render(<Library client={client} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} onProjectLost={vi.fn()} />);
    await screen.findByTestId('document-table');
    fireEvent.change(screen.getByLabelText('Lọc theo tên'), { target: { value: 'doi-SOAT' } });
    expect(paths()).toEqual(['nghiệp-vụ/Đối-soát.md']);
    expect(fold('Đối Soát')).toBe('doi soat');
  });

  it('marks a draft that a folder sent and the commit of the published text', async () => {
    const git = { commit: 'fedcba9876543210', modified: false };
    const base = row({ id: 'd1', path: 'src/a.ts', can_write: true });
    if (base.head === null) throw new Error('head');
    const mine = { draft: draft({ id: 'dr', source: 'sync', git }), job: null };
    const listed = { ...base, head: { ...base.head, source: 'sync', git }, my_draft: mine };
    const client = fakeClient({
      list: () => Promise.resolve({ kind: 'ok', etag: 'v1', library: lib('p1', [listed, row({ id: 'd2', path: 'b.md' })]) }),
      open: () => Promise.resolve(ok({ document: listed, content: 'let a = 1;\n' })),
    });
    render(<Library client={client} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} onProjectLost={vi.fn()} />);
    expect((await screen.findAllByTestId('row-draft-origin')).map((node) => node.textContent)).toEqual([
      'Nháp gửi từ thư mục, commit fedcba98',
    ]);
    const [view] = screen.getAllByTestId('row-view');
    if (view === undefined) throw new Error('view');
    fireEvent.click(view);
    expect((await screen.findByTestId('viewer-revision')).textContent).toContain('commit fedcba98');
  });

  it('labels draft, indexing and conflict states', () => {
    const base = row({ id: 'd1', path: 'a.md' });
    const mine = (state: 'queued' | 'conflict' | 'failed') => ({
      draft: draft({ id: 'dr', base_revision_id: null }),
      job: job({ id: 'j', state }),
    });
    expect(statusOf(base)).toBe('Đã công bố');
    expect(statusOf({ ...base, my_draft: mine('queued') })).toBe('Đang lập chỉ mục');
    expect(statusOf({ ...base, my_draft: mine('conflict') })).toBe('Xung đột');
    expect(statusOf({ ...base, my_draft: mine('failed') })).toBe('Công bố lỗi');
    expect(statusOf({ ...base, state: 'withdrawn' })).toBe('Đã thu hồi');
  });

  it('says on each row how the document stands and opens its profile', async () => {
    const owner = { id: 'u-a', name: 'Biên tập A', active: true };
    const rule = { code: 'RET', scope: 'x', owner, effective_from: '2027-01-01T00:00:00Z', effective_to: null, approved: true, pending: false };
    const documents = [
      row({ id: 'd1', path: 'a.md', profile: { ...rule, standing: 'in_effect' } }),
      row({ id: 'd2', path: 'b.md', profile: { ...rule, standing: 'scheduled', pending: true }, can_write: true }),
      row({ id: 'd3', path: 'c.md', profile: { ...rule, standing: 'replaced' } }),
      row({ id: 'd4', path: 'nhap.md', head: null, can_write: true }),
      row({ id: 'd5', path: 'thuong.md' }),
    ];
    const profile = vi.fn(() => Promise.resolve(ok(report())));
    const client = fakeClient({ list: () => Promise.resolve({ kind: 'ok', etag: 'v1', library: lib('p1', documents) }) });
    render(
      <Library client={client} knowledge={fakeKnowledge({ profile })} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} onProjectLost={vi.fn()} />,
    );
    await screen.findByTestId('document-table');
    const effects = screen.getAllByTestId('row-effect').map((node) => node.textContent);
    expect(effects[0]).toBe('Còn hiệu lực');
    expect(effects[1]).toContain('2027-01-01 00:00:00 UTC');
    expect(effects[1]).toContain('Hồ sơ chờ duyệt');
    expect(effects.slice(2)).toEqual(['Đã được thay']);
    fireEvent.click(screen.getByTestId('row-profile'));
    await screen.findByTestId('profile-none');
    expect(profile).toHaveBeenCalledWith('p1', 'd4');
  });

  it('opens a restored text in the editor, on its comparison with the published one', async () => {
    const listed = row({ id: 'd1', path: 'a.md', can_write: true });
    const made = draft({ id: 'dr7', restored_from: 'rev0-cccc' });
    const client = fakeClient({
      list: () => Promise.resolve({ kind: 'ok', etag: 'v1', library: lib('p1', [listed]) }),
      open: () => Promise.resolve(ok({ document: listed, content: 'Giữ 48 giờ.\n' })),
      openDraft: () => Promise.resolve(ok({ draft: made, content: 'Giữ 24 giờ.\n' })),
    });
    const knowledge = fakeKnowledge({
      history: () => Promise.resolve(ok({ head: listed.head?.revision_id ?? '', revisions: [revision(2, { revision_id: listed.head?.revision_id ?? '' }), revision(1)], total: 2 })),
      restore: () => Promise.resolve(ok(made)),
    });
    render(<Library client={client} knowledge={knowledge} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} onProjectLost={vi.fn()} />);
    fireEvent.click(await screen.findByTestId('row-view'));
    fireEvent.click(await screen.findByTestId('tab-history'));
    fireEvent.click(await screen.findByTestId('history-restore'));
    const editor = await screen.findByTestId('editor');
    await waitFor(() => {
      expect(within(editor).getByTestId('diff-view').textContent).toContain('Giữ 24 giờ.');
    });
    expect(within(editor).getByTestId('editor-restored').textContent).toContain('revision mới');
  });

  it('has no question box, chat or generated answer anywhere', async () => {
    const client = fakeClient({
      list: () => Promise.resolve({ kind: 'ok', etag: 'v1', library: lib('p1', [row({ id: 'd1', path: 'a.md' })], { role: 'editor', can_create: true }) }),
    });
    const { container } = render(<Library client={client} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} onProjectLost={vi.fn()} />);
    await screen.findByTestId('document-table');
    const text = container.textContent.toLowerCase();
    for (const word of ['chat', 'hỏi', 'trợ lý', 'câu trả lời', 'assistant']) expect(text).not.toContain(word);
    expect(screen.getByRole('search').textContent).toContain('Tìm trong nội dung thư viện');
  });
});
