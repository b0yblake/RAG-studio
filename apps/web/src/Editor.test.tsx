import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { Editor, type EditorProps } from './Editor.tsx';
import type { DocumentInfo, JobInfo, LibraryClient, ListedDocument } from './libraryApi.ts';
import { draft, err, fakeClient, job, network, ok, row } from './testFakes.ts';

afterEach(cleanup);

const V1 = '# Đối soát\n\n## Nội bộ\nALPHA731 được xử lý sau 24 giờ.\n';
const V2 = V1.replace('24 giờ', '48 giờ');

function doc(over: Partial<DocumentInfo> = {}): DocumentInfo {
  return {
    id: 'd1',
    path: 'business/payment.md',
    media_type: 'text/markdown',
    restricted: false,
    kind: null,
    state: 'active',
    etag: 'e1',
    head: { revision_id: 'rev-d1-1-aaaaaaaa', author_id: 'u-a', size: V1.length, published_at: null, source: 'web', git: null, restored_from: null },
    updated_at: '2026-12-19T10:00:00Z',
    ...over,
  };
}

function setup(client: LibraryClient, listed: ListedDocument, over: Partial<EditorProps> = {}) {
  const props: EditorProps = {
    client,
    projectId: 'p1',
    target: { kind: 'existing', document: listed },
    row: listed,
    offline: false,
    jobPollMs: 5,
    onClose: vi.fn(),
    onChanged: vi.fn(),
    onSessionLost: vi.fn(),
    ...over,
  };
  render(<Editor {...props} />);
  return props;
}

const textarea = () => screen.getByTestId<HTMLTextAreaElement>('editor-text');
const state = () => screen.getByTestId('editor-state').textContent;
const type = (text: string) => {
  fireEvent.change(textarea(), { target: { value: text } });
};

describe('Editor', () => {
  it('says that a draft came from a folder, and shows code as its own text', async () => {
    const git = { commit: '0123456789abcdef', modified: true };
    const mine = draft({ id: 'dr1', base_revision_id: 'rev-d1-1-aaaaaaaa', source: 'sync', git });
    const code = 'export const a = <b>1</b>;\n# not a heading\n';
    const over = { path: 'src/a.tsx', media_type: 'text/plain' };
    const client = fakeClient({
      open: () => Promise.resolve(ok({ document: doc(over), content: V1 })),
      openDraft: () => Promise.resolve(ok({ draft: mine, content: code })),
    });
    setup(client, row({ id: 'd1', ...over, can_write: true, my_draft: { draft: mine, job: null } }));
    await waitFor(() => {
      expect(textarea().value).toBe(code);
    });
    const origin = screen.getByTestId('editor-origin').textContent;
    expect(origin).toContain('commit 01234567');
    expect(origin).toContain('chưa commit');
    fireEvent.click(screen.getByRole('tab', { name: 'Xem trước' }));
    expect(screen.getByTestId('plain-preview').textContent).toBe(code);
    expect(screen.queryByRole('heading', { name: 'not a heading' })).toBeNull();
  });

  it('starts a draft on first save and then saves with the draft ETag', async () => {
    const startDraft = vi.fn(() => Promise.resolve(ok(draft({ id: 'dr1', etag: 'de1' }))));
    const saveDraft = vi.fn(() => Promise.resolve(ok(draft({ id: 'dr1', etag: 'de2' }))));
    const client = fakeClient({ open: () => Promise.resolve(ok({ document: doc(), content: V1 })), startDraft, saveDraft });
    const props = setup(client, row({ id: 'd1', path: 'business/payment.md', can_write: true }));
    await waitFor(() => {
      expect(textarea().value).toBe(V1);
    });
    type(V2);
    expect(state()).toBe('Có thay đổi chưa lưu.');
    fireEvent.click(screen.getByRole('button', { name: 'Lưu nháp' }));
    await waitFor(() => {
      expect(state()).toContain('Đã lưu nháp');
    });
    expect(startDraft).toHaveBeenCalledWith('p1', 'd1', V2);
    expect(props.onChanged).toHaveBeenCalled();
    type(`${V2}thêm\n`);
    fireEvent.click(screen.getByRole('button', { name: 'Lưu nháp' }));
    await waitFor(() => {
      expect(saveDraft).toHaveBeenCalledWith('p1', 'dr1', 'de1', `${V2}thêm\n`);
    });
  });

  it('publishes once for a double click and follows the job to published', async () => {
    const jobs: JobInfo[] = [job({ id: 'j1', state: 'indexing' }), job({ id: 'j1', state: 'published', revision_id: 'rev-d1-2-bbbbbbbb' })];
    const publish = vi.fn(() => Promise.resolve(ok({ job: job({ id: 'j1' }), replayed: false })));
    const client = fakeClient({
      open: () => Promise.resolve(ok({ document: doc(), content: V1 })),
      openDraft: () => Promise.resolve(ok({ draft: draft({ id: 'dr1', etag: 'de1' }), content: V2 })),
      publish,
      job: () => Promise.resolve(ok(jobs.shift() ?? job({ id: 'j1', state: 'published' }))),
    });
    const listed = row({ id: 'd1', path: 'business/payment.md', can_write: true, my_draft: { draft: draft({ id: 'dr1' }), job: null } });
    const keys = vi.fn(() => 'web-key-0001');
    const props = setup(client, listed, { newKey: keys });
    await waitFor(() => {
      expect(textarea().value).toBe(V2);
    });
    const button = screen.getByRole('button', { name: 'Công bố' });
    fireEvent.click(button);
    fireEvent.click(button);
    await waitFor(() => {
      expect(state()).toContain('Đã công bố revision rev-d1-2');
    });
    expect(publish).toHaveBeenCalledTimes(1);
    expect(publish).toHaveBeenCalledWith('p1', 'd1', {
      documentEtag: 'e1',
      draftId: 'dr1',
      baseRevisionId: 'rev-d1-1-aaaaaaaa',
      key: 'web-key-0001',
    });
    expect(props.onChanged).toHaveBeenCalled();
    // Nothing left to compare: the published text is the new original.
    fireEvent.click(screen.getByRole('tab', { name: 'So sánh với bản gốc' }));
    expect(screen.getByTestId('diff-empty')).toBeTruthy();
  });

  it('cancels a publish that is still being indexed and keeps the draft to publish again', async () => {
    let current = job({ id: 'j1', state: 'indexing' });
    const publish = vi.fn<LibraryClient['publish']>(() => Promise.resolve(ok({ job: current, replayed: false })));
    const cancelJob = vi.fn<LibraryClient['cancelJob']>(() => {
      current = job({ id: 'j1', state: 'cancelled', error_code: 'cancelled_on_request' });
      return Promise.resolve(ok(current));
    });
    const client = fakeClient({
      open: () => Promise.resolve(ok({ document: doc(), content: V1 })),
      openDraft: () => Promise.resolve(ok({ draft: draft({ id: 'dr1' }), content: V2 })),
      publish,
      job: () => Promise.resolve(ok(current)),
      cancelJob,
    });
    const keys = vi.fn().mockReturnValueOnce('web-key-0001').mockReturnValueOnce('web-key-0002');
    setup(client, row({ id: 'd1', path: 'business/payment.md', can_write: true, my_draft: { draft: draft({ id: 'dr1' }), job: null } }), {
      newKey: keys,
    });
    await waitFor(() => {
      expect(textarea().value).toBe(V2);
    });
    expect(screen.queryByTestId('editor-cancel')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Công bố' }));
    const cancel = await screen.findByTestId('editor-cancel');
    fireEvent.click(cancel);
    fireEvent.click(cancel);
    await waitFor(() => {
      expect(state()).toContain('Đã hủy lượt công bố');
    });
    expect(cancelJob).toHaveBeenCalledTimes(1);
    expect(cancelJob).toHaveBeenCalledWith('p1', 'j1');
    expect(textarea().value).toBe(V2);
    expect(screen.queryByTestId('editor-cancel')).toBeNull();
    // Publishing again is a new request, not a retry of the cancelled one.
    current = job({ id: 'j2', state: 'published', revision_id: 'rev-2' });
    fireEvent.click(screen.getByRole('button', { name: 'Công bố' }));
    await waitFor(() => {
      expect(state()).toContain('Đã công bố');
    });
    expect(publish.mock.calls.map((call) => call[2].key)).toEqual(['web-key-0001', 'web-key-0002']);
  });

  it('keeps the text through a network error and retries with the same key', async () => {
    const publish = vi
      .fn<LibraryClient['publish']>()
      .mockResolvedValueOnce(network())
      .mockResolvedValueOnce(ok({ job: job({ id: 'j1', state: 'published', revision_id: 'rev-2' }), replayed: true }));
    const client = fakeClient({
      open: () => Promise.resolve(ok({ document: doc(), content: V1 })),
      openDraft: () => Promise.resolve(ok({ draft: draft({ id: 'dr1' }), content: V2 })),
      publish,
    });
    const keys = vi.fn().mockReturnValueOnce('web-key-0001').mockReturnValueOnce('web-key-0002');
    setup(client, row({ id: 'd1', path: 'business/payment.md', can_write: true, my_draft: { draft: draft({ id: 'dr1' }), job: null } }), {
      newKey: keys,
    });
    await waitFor(() => {
      expect(textarea().value).toBe(V2);
    });
    fireEvent.click(screen.getByRole('button', { name: 'Công bố' }));
    await waitFor(() => {
      expect(state()).toContain('Mất kết nối tới Hub');
    });
    expect(textarea().value).toBe(V2);
    fireEvent.click(screen.getByRole('button', { name: 'Công bố' }));
    await waitFor(() => {
      expect(state()).toContain('Đã công bố');
    });
    expect(publish.mock.calls.map((call) => call[2].key)).toEqual(['web-key-0001', 'web-key-0001']);
    expect(keys).toHaveBeenCalledTimes(1);
  });

  it.each([
    ['storage_full', 'hết chỗ trống'],
    ['unavailable', 'sự cố với kho'],
  ])('keeps the text when the Hub cannot store it (%s) and saves it later', async (code, said) => {
    const saveDraft = vi
      .fn<LibraryClient['saveDraft']>()
      .mockResolvedValueOnce(err(503, code))
      .mockResolvedValueOnce(ok(draft({ id: 'dr1', etag: 'e-2' })));
    const client = fakeClient({
      open: () => Promise.resolve(ok({ document: doc(), content: V1 })),
      openDraft: () => Promise.resolve(ok({ draft: draft({ id: 'dr1' }), content: V1 })),
      saveDraft,
    });
    setup(client, row({ id: 'd1', path: 'business/payment.md', can_write: true, my_draft: { draft: draft({ id: 'dr1' }), job: null } }));
    await waitFor(() => {
      expect(textarea().value).toBe(V1);
    });
    fireEvent.change(textarea(), { target: { value: V2 } });
    fireEvent.click(screen.getByRole('button', { name: 'Lưu nháp' }));
    await waitFor(() => {
      expect(state()).toContain(said);
    });
    expect(state()).toContain('Nội dung vẫn còn trong trang này');
    expect(textarea().value).toBe(V2);
    fireEvent.click(screen.getByRole('button', { name: 'Lưu nháp' }));
    await waitFor(() => {
      expect(state()).not.toContain(said);
    });
    expect(saveDraft).toHaveBeenCalledTimes(2);
    expect(textarea().value).toBe(V2);
  });

  it('shows who published first, compares and carries the text onto the new head', async () => {
    const heads = [
      { document: doc(), content: V1 },
      { document: doc({ etag: 'e2', head: { revision_id: 'rev-d1-2-eeeeeeee', author_id: 'u-e', size: 1, published_at: null, source: 'web', git: null, restored_from: null } }), content: V1.replace('24 giờ', '36 giờ') },
    ];
    let current = { document: doc(), content: V1 };
    const startDraft = vi.fn(() => Promise.resolve(ok(draft({ id: 'dr2', base_revision_id: 'rev-d1-2-eeeeeeee' }))));
    const publish = vi
      .fn<LibraryClient['publish']>()
      .mockResolvedValueOnce(err(409, 'base_changed', { head_revision_id: 'rev-d1-2-eeeeeeee' }))
      .mockResolvedValueOnce(ok({ job: job({ id: 'j2', state: 'published', revision_id: 'rev-d1-3' }), replayed: false }));
    const client = fakeClient({
      open: () => Promise.resolve(ok(current)),
      openDraft: () => Promise.resolve(ok({ draft: draft({ id: 'dr1' }), content: V2 })),
      startDraft,
      publish,
    });
    setup(client, row({ id: 'd1', path: 'business/payment.md', can_write: true, my_draft: { draft: draft({ id: 'dr1' }), job: null } }));
    await waitFor(() => {
      expect(textarea().value).toBe(V2);
    });
    current = heads[1] ?? current;
    fireEvent.click(screen.getByRole('button', { name: 'Công bố' }));
    const conflict = await screen.findByTestId('conflict');
    expect(state()).toContain('Xung đột');
    expect(conflict.textContent).toContain('36 giờ');
    expect(conflict.textContent).toContain('48 giờ');
    expect(screen.getByRole('button', { name: 'Công bố' })).toHaveProperty('disabled', true);
    fireEvent.click(screen.getByRole('button', { name: 'Tạo nháp mới từ bản mới nhất' }));
    await waitFor(() => {
      expect(state()).toContain('Đã tạo nháp mới trên bản mới nhất');
    });
    expect(startDraft).toHaveBeenCalledWith('p1', 'd1', V2);
    expect(screen.getByTestId('diff-view').textContent).toContain('36 giờ');
    fireEvent.click(screen.getByRole('button', { name: 'Công bố' }));
    await waitFor(() => {
      expect(state()).toContain('Đã công bố');
    });
    expect(publish.mock.calls[1]?.[2]).toMatchObject({ draftId: 'dr2', baseRevisionId: 'rev-d1-2-eeeeeeee', documentEtag: 'e2' });
    expect(publish.mock.calls[0]?.[2].key).not.toBe(publish.mock.calls[1]?.[2].key);
  });

  it('offers to keep mine or take the Hub copy when the draft was saved elsewhere', async () => {
    const saveDraft = vi
      .fn<LibraryClient['saveDraft']>()
      .mockResolvedValueOnce(err(412, 'etag_mismatch'))
      .mockResolvedValueOnce(ok(draft({ id: 'dr1', etag: 'de3' })));
    const openDraft = vi
      .fn<LibraryClient['openDraft']>()
      .mockResolvedValueOnce(ok({ draft: draft({ id: 'dr1', etag: 'de1' }), content: V1 }))
      .mockResolvedValueOnce(ok({ draft: draft({ id: 'dr1', etag: 'de2' }), content: `${V1}tab khác\n` }));
    const client = fakeClient({ open: () => Promise.resolve(ok({ document: doc(), content: V1 })), openDraft, saveDraft });
    setup(client, row({ id: 'd1', path: 'business/payment.md', can_write: true, my_draft: { draft: draft({ id: 'dr1' }), job: null } }));
    await waitFor(() => {
      expect(state()).not.toBe('Đang tải…');
    });
    type(V2);
    fireEvent.click(screen.getByRole('button', { name: 'Lưu nháp' }));
    const conflict = await screen.findByTestId('conflict');
    expect(conflict.textContent).toContain('tab khác');
    fireEvent.click(screen.getByRole('button', { name: 'Giữ nội dung của tôi' }));
    await waitFor(() => {
      expect(state()).toContain('Đã lưu nội dung của bạn');
    });
    expect(saveDraft.mock.calls[1]).toEqual(['p1', 'dr1', 'de2', V2]);
  });

  it('refuses to edit without the write permission', async () => {
    const client = fakeClient({ open: () => Promise.resolve(ok({ document: doc(), content: V1 })) });
    setup(client, row({ id: 'd1', path: 'business/payment.md', can_write: false }));
    await waitFor(() => {
      expect(textarea().value).toBe(V1);
    });
    expect(screen.getByTestId('editor-readonly')).toBeTruthy();
    expect(textarea().readOnly).toBe(true);
    expect(screen.getByRole('button', { name: 'Lưu nháp' })).toHaveProperty('disabled', true);
    expect(screen.getByRole('button', { name: 'Công bố' })).toHaveProperty('disabled', true);
  });

  it('creates a new document, previews it and publishes it', async () => {
    const createDocument = vi.fn(() =>
      Promise.resolve(ok({ document: doc({ id: 'd9', head: null }), draft: draft({ id: 'dr9', document_id: 'd9', base_revision_id: null }) })),
    );
    const publish = vi.fn(() => Promise.resolve(ok({ job: job({ id: 'j9', state: 'published', revision_id: 'rev-9' }), replayed: false })));
    const client = fakeClient({
      createDocument,
      open: () => Promise.resolve(ok({ document: doc({ id: 'd9', etag: 'e9', head: null }), content: null })),
      publish,
    });
    render(
      <Editor
        client={client}
        projectId="p1"
        target={{ kind: 'new' }}
        row={null}
        offline={false}
        jobPollMs={5}
        newKey={() => 'web-key-0009'}
        onClose={vi.fn()}
        onChanged={vi.fn()}
        onSessionLost={vi.fn()}
      />,
    );
    expect(screen.getByRole('button', { name: 'Công bố' })).toHaveProperty('disabled', true);
    fireEvent.change(screen.getByLabelText('Đường dẫn trong project'), { target: { value: 'nghiep-vu/moi.md' } });
    type('# Mới\n\n**quan trọng**\n');
    fireEvent.click(screen.getByRole('tab', { name: 'Xem trước' }));
    expect(screen.getByTestId('markdown-preview').querySelector('strong')?.textContent).toBe('quan trọng');
    fireEvent.click(screen.getByRole('button', { name: 'Công bố' }));
    await waitFor(() => {
      expect(state()).toContain('Đã công bố');
    });
    expect(createDocument).toHaveBeenCalledWith('p1', 'nghiep-vu/moi.md', '# Mới\n\n**quan trọng**\n', null);
    expect(publish).toHaveBeenCalledWith('p1', 'd9', { documentEtag: 'e9', draftId: 'dr9', baseRevisionId: null, key: 'web-key-0009' });
  });

  it('starts a new document from a template and says what it waits for', async () => {
    const createDocument = vi.fn(() =>
      Promise.resolve(ok({ document: doc({ id: 'd9', head: null, kind: 'bug' }), draft: draft({ id: 'dr9', document_id: 'd9', base_revision_id: null }) })),
    );
    const client = fakeClient({ createDocument });
    setup(client, row({ id: 'unused', path: 'unused.md' }), { target: { kind: 'new' }, row: null });
    fireEvent.change(screen.getByTestId('editor-kind'), { target: { value: 'business' } });
    expect(textarea().value).toContain('## Phạm vi áp dụng');
    // Another kind takes its own text while nothing was written.
    fireEvent.change(screen.getByTestId('editor-kind'), { target: { value: 'bug' } });
    expect(textarea().value).toContain('## Kết luận đúng');
    type('# Lỗi: trả 24 giờ\n');
    fireEvent.change(screen.getByTestId('editor-kind'), { target: { value: 'uat' } });
    expect(textarea().value).toBe('# Lỗi: trả 24 giờ\n');
    fireEvent.change(screen.getByTestId('editor-kind'), { target: { value: 'bug' } });
    fireEvent.change(screen.getByLabelText('Đường dẫn trong project'), { target: { value: 'bug/a.md' } });
    fireEvent.click(screen.getByRole('button', { name: 'Lưu nháp' }));
    await waitFor(() => {
      expect(state()).toContain('cần hồ sơ được duyệt');
    });
    expect(createDocument).toHaveBeenCalledWith('p1', 'bug/a.md', '# Lỗi: trả 24 giờ\n', 'bug');
  });

  it('names a refusal about the profile instead of a change by somebody else', async () => {
    const mine = draft({ id: 'dr1' });
    const open = vi.fn(() => Promise.resolve(ok({ document: doc(), content: V1 })));
    const publish = vi
      .fn<LibraryClient['publish']>()
      .mockResolvedValueOnce(err(409, 'approval_required'))
      .mockResolvedValue(ok({ job: job({ id: 'j1', state: 'conflict', error_code: 'approval_pending' }), replayed: false }));
    const client = fakeClient({ open, publish, openDraft: () => Promise.resolve(ok({ draft: mine, content: V2 })) });
    setup(client, row({ id: 'd1', path: 'business/payment.md', can_write: true, my_draft: { draft: mine, job: null } }));
    await waitFor(() => {
      expect(textarea().value).toBe(V2);
    });
    fireEvent.click(screen.getByRole('button', { name: 'Công bố' }));
    await waitFor(() => {
      expect(state()).toContain('cần hồ sơ được duyệt');
    });
    fireEvent.click(screen.getByRole('button', { name: 'Công bố' }));
    await waitFor(() => {
      expect(state()).toContain('đang chờ duyệt');
    });
    expect(screen.queryByTestId('conflict')).toBeNull();
    expect(textarea().value).toBe(V2);
  });

  it('opens a restored draft on its comparison and says what stays as it is', async () => {
    const mine = draft({ id: 'dr1', restored_from: 'rev-d1-0-cccccccc' });
    const client = fakeClient({
      open: () => Promise.resolve(ok({ document: doc(), content: V2 })),
      openDraft: () => Promise.resolve(ok({ draft: mine, content: V1 })),
    });
    const listed = row({ id: 'd1', path: 'business/payment.md', can_write: true, my_draft: { draft: mine, job: null } });
    setup(client, listed, { target: { kind: 'existing', document: listed, view: 'diff' } });
    await waitFor(() => {
      expect(screen.getByTestId('diff-view').textContent).toContain('24 giờ');
    });
    expect(screen.getByTestId('diff-view').textContent).toContain('48 giờ');
    expect(screen.getByTestId('editor-restored').textContent).toContain('rev-d1-0');
    expect(screen.queryByTestId('editor-origin')).toBeNull();
  });

  it('says so when the Hub is unreachable and keeps the buffer visible', async () => {
    const client = fakeClient({ open: () => Promise.resolve(ok({ document: doc(), content: V1 })) });
    setup(client, row({ id: 'd1', path: 'business/payment.md', can_write: true }), { offline: true });
    await waitFor(() => {
      expect(textarea().value).toBe(V1);
    });
    expect(screen.getByTestId('editor-offline').textContent).toContain('không lưu vào trình duyệt');
  });
});
