import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import type { DraftInfo, ListedDocument } from '../libraryApi.ts';
import { draft, err, fakeKnowledge, network, ok, profile, report, revision, row } from '../testFakes.ts';
import { DocumentPanel, type DocumentPanelProps, type DocumentTab, tabsOf } from './DocumentPanel.tsx';
import type { KnowledgeClient, ProfileInput } from './knowledgeApi.ts';
import { toLocal } from './times.ts';

afterEach(cleanup);

const DOC = row({ id: 'd1', path: 'business/v1.md', can_write: true });
const NEXT = row({ id: 'd2', path: 'business/v2.md' });
const RULE = row({
  id: 'd3',
  path: 'business/cu.md',
  profile: {
    code: 'PAY-RET',
    scope: 'toàn dự án',
    owner: { id: 'u-a', name: 'Biên tập A', active: true },
    effective_from: '2026-01-01T00:00:00Z',
    effective_to: null,
    approved: true,
    pending: false,
    standing: 'in_effect',
  },
});

function open(client: KnowledgeClient, document: ListedDocument, tab: DocumentTab, over: Partial<DocumentPanelProps> = {}) {
  const props: DocumentPanelProps = {
    client,
    projectId: 'p1',
    document,
    documents: [document, NEXT, RULE],
    tab,
    version: 'v1',
    editing: false,
    content: <p>nội dung đã công bố</p>,
    onTab: vi.fn(),
    onOpen: vi.fn(),
    onRestored: vi.fn(),
    onChanged: vi.fn(),
    onClose: vi.fn(),
    onSessionLost: vi.fn(),
    ...over,
  };
  const view = render(<DocumentPanel {...props} />);
  return { props, view };
}

const fill = (label: string | RegExp, value: string) => {
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
};

describe('tabs', () => {
  it('follow what the Hub allows the person', () => {
    const reader = { ...DOC, can_write: false };
    expect(tabsOf(reader)).toEqual(['content', 'profile']);
    expect(tabsOf(DOC)).toEqual(['content', 'profile', 'history']);
    expect(tabsOf({ ...DOC, can_withdraw: true, channels: [] })).toEqual(['content', 'profile', 'history', 'manage']);
    expect(tabsOf({ ...DOC, head: null })).toEqual(['profile', 'history']);
    expect(tabsOf({ ...reader, state: 'withdrawn', channels: [] })).toEqual(['profile', 'history']);
  });

  it('say which revision an AI must cite, without a question box', () => {
    const { view } = open(fakeKnowledge(), { ...DOC, channels: [] }, 'content');
    const check = screen.getByTestId('ai-check');
    expect(within(check).getByTestId('ai-check-revision').textContent).toBe(DOC.head?.revision_id);
    expect(check.textContent).toContain('chưa chia sẻ cho kênh cloud');
    expect(view.container.querySelectorAll('input, textarea')).toHaveLength(0);
  });
});

describe('profile', () => {
  it('shows what replaces the document, since when, and what must go with it', async () => {
    const seen = report({
      kind: 'business',
      standing: 'in_effect',
      approved: profile({
        effective_to: '2027-06-01T00:00:00Z',
        requires: [{ id: 'd9', path: 'business/ngoai-le.md' }],
        checked: [{ id: 'd3', path: 'business/cu.md', revision_id: 'rev-old-1', current: false }],
        owner: { id: 'u-x', name: 'Người đã rời', active: false },
      }),
      replaced_by: { id: 'd2', path: 'business/v2.md', from: '2027-01-01T00:00:00Z', published: false },
      required_by: [{ id: 'd3', path: 'business/cu.md' }],
      can_propose: false,
    });
    const { props } = open(fakeKnowledge({ profile: () => Promise.resolve(ok(seen)) }), { ...DOC, can_write: false }, 'profile');
    const by = await screen.findByTestId('profile-replaced-by');
    expect(by.textContent).toContain('2027-01-01 00:00:00 UTC');
    expect(by.textContent).toContain('chưa công bố');
    expect(screen.getByTestId('profile-standing').textContent).toContain('Còn hiệu lực tới');
    const facts = screen.getByTestId('profile-approved').textContent;
    for (const part of ['PAY-RET', 'Không còn trong project', 'business/ngoai-le.md', 'Nguồn đã có bản khác']) {
      expect(facts).toContain(part);
    }
    expect(screen.getByTestId('profile-required-by').textContent).toContain('business/cu.md');
    fireEvent.click(within(by).getByRole('button', { name: 'business/v2.md' }));
    expect(props.onOpen).toHaveBeenCalledWith('d2');
    expect(screen.queryByTestId('profile-edit')).toBeNull();
  });

  it('proposes in UTC with documents picked by path, and keeps the form on a refusal', async () => {
    const waiting = report({ etag: 'P2', proposed: profile({ state: 'proposed', decided_by: null, decided_at: null }) });
    const propose = vi
      .fn<KnowledgeClient['propose']>()
      .mockResolvedValueOnce(err(409, 'rule_conflict'))
      .mockResolvedValueOnce(network())
      .mockResolvedValue(ok(waiting));
    const { props } = open(fakeKnowledge({ profile: () => Promise.resolve(ok(report())), propose }), DOC, 'profile');
    fireEvent.click(await screen.findByTestId('profile-edit'));
    fill('Mã', ' PAY-RET ');
    fill('Phạm vi áp dụng', 'toàn dự án');
    fill('Nguồn', 'Biên bản 12');
    fill(/Có hiệu lực từ/, toLocal('2027-01-01T00:00:00Z'));
    expect(screen.getByTestId('profile-times').textContent).toContain('2027-01-01 00:00:00 UTC');
    // Only a document with an approved profile can be replaced.
    const replaced = screen.getByTestId('pick-supersedes');
    fill('Thay cho', 'business/v2.md');
    fireEvent.click(within(replaced).getByRole('button', { name: 'Thêm' }));
    expect(within(replaced).getByRole('alert')).toBeTruthy();
    fill('Thay cho', 'business/cu.md');
    fireEvent.click(within(replaced).getByRole('button', { name: 'Thêm' }));
    expect(screen.queryByLabelText('Thay cho')).toBeNull();
    const needs = screen.getByTestId('pick-requires');
    fill('Ngoại lệ bắt buộc', 'business/v2.md');
    fireEvent.click(within(needs).getByRole('button', { name: 'Thêm' }));

    fireEvent.click(screen.getByTestId('profile-submit'));
    expect((await screen.findByTestId('profile-error')).textContent).toContain('cùng thời gian và phạm vi');
    const wanted: ProfileInput = {
      kind: 'business',
      code: 'PAY-RET',
      scope: 'toàn dự án',
      owner_id: null,
      source: 'Biên bản 12',
      tests: '',
      effective_from: '2027-01-01T00:00:00Z',
      effective_to: null,
      supersedes: 'd3',
      requires: ['d2'],
      checked: [],
    };
    expect(propose).toHaveBeenCalledWith('p1', 'd1', 'P1', wanted);
    fireEvent.click(screen.getByTestId('profile-submit'));
    await waitFor(() => {
      expect(screen.getByTestId('profile-error').textContent).toContain('Mất kết nối');
    });
    expect(screen.getByLabelText<HTMLInputElement>('Mã').value).toBe(' PAY-RET ');
    fireEvent.click(screen.getByTestId('profile-submit'));
    await screen.findByTestId('profile-proposed');
    expect(screen.queryByTestId('profile-form')).toBeNull();
    expect(props.onChanged).toHaveBeenCalled();
    // An editor sees no decision to take.
    expect(screen.queryByTestId('profile-approve')).toBeNull();
    expect(screen.getByTestId('profile-cancel')).toBeTruthy();
  });

  it('lets an admin decide on the proposal shown, with a reason to reject', async () => {
    const waiting = report({ etag: 'P7', can_decide: true, proposed: profile({ state: 'proposed', decided_by: null }) });
    const decide = vi
      .fn<KnowledgeClient['decide']>()
      .mockResolvedValueOnce(err(412, 'etag_mismatch'))
      .mockResolvedValue(ok(report({ etag: 'P8', history: [profile({ state: 'rejected', reason: 'Chưa chốt' })] })));
    const { props } = open(fakeKnowledge({ profile: () => Promise.resolve(ok(waiting)), decide }), DOC, 'profile');
    const approve = await screen.findByTestId('profile-approve');
    expect(screen.getByTestId('profile-reject')).toHaveProperty('disabled', true);
    fireEvent.click(approve);
    expect((await screen.findByTestId('decision-error')).textContent).toContain('người khác đổi');
    expect(props.onChanged).toHaveBeenCalledTimes(1);
    fill('Lý do từ chối', 'Chưa chốt');
    fireEvent.click(screen.getByTestId('profile-reject'));
    expect((await screen.findByTestId('profile-history')).textContent).toContain('Chưa chốt');
    expect(decide.mock.calls.map((call) => call.slice(2))).toEqual([
      ['P7', { decision: 'approve' }],
      ['P7', { decision: 'reject', reason: 'Chưa chốt' }],
    ]);
  });

  it('warns before an approval that lets a replaced document be in effect again', async () => {
    const old = { id: 'd3', path: 'business/cu.md' };
    const approved = profile({ effective_from: '2027-01-01T00:00:00Z', supersedes: old });
    const cases: [Partial<ReturnType<typeof profile>>, string | null][] = [
      [{ supersedes: null }, 'không còn bị tài liệu này thay'],
      [{ supersedes: old, effective_from: '2027-03-01T00:00:00Z' }, 'chỉ bị thay từ'],
      [{ supersedes: old, effective_from: '2027-01-01T00:00:00Z' }, null],
    ];
    for (const [change, words] of cases) {
      const seen = report({ approved, can_decide: true, proposed: profile({ effective_from: '2027-01-01T00:00:00Z', ...change, state: 'proposed' }) });
      const { view } = open(fakeKnowledge({ profile: () => Promise.resolve(ok(seen)) }), DOC, 'profile');
      await screen.findByTestId('profile-approve');
      const warning = screen.queryByTestId('proposal-frees');
      if (words === null) expect(warning).toBeNull();
      else {
        expect(warning?.textContent).toContain(words);
        expect(warning?.textContent).toContain('business/cu.md');
      }
      view.unmount();
    }
  });

  it('keeps an open form when the profile changes and says so', async () => {
    let etag = 'P1';
    const client = fakeKnowledge({ profile: () => Promise.resolve(ok(report({ etag }))) });
    const { props, view } = open(client, DOC, 'profile');
    fireEvent.click(await screen.findByTestId('profile-edit'));
    fill('Mã', 'ABC');
    etag = 'P2';
    view.rerender(<DocumentPanel {...props} version="v2" />);
    await screen.findByTestId('form-stale');
    expect(screen.getByLabelText<HTMLInputElement>('Mã').value).toBe('ABC');
  });
});

describe('history', () => {
  const texts: Record<string, string> = { [revision(1).revision_id]: 'Giữ 24 giờ.\n', [revision(2).revision_id]: 'Giữ 48 giờ.\n' };
  const head = { ...DOC, head: DOC.head === null ? null : { ...DOC.head, revision_id: revision(2).revision_id } };
  const client = (over: Partial<KnowledgeClient> = {}) =>
    fakeKnowledge({
      history: () =>
        Promise.resolve(ok({ head: revision(2).revision_id, revisions: [revision(2, { state: 'published', author_name: 'Biên tập E', publisher_name: 'Quản trị' }), revision(1)], total: 2 })),
      revisionText: (_project, _document, id) => Promise.resolve(ok(texts[id] ?? '')),
      ...over,
    });

  it('shows who turned 24 into 48 hours', async () => {
    open(client(), head, 'history');
    await waitFor(() => {
      expect(screen.getByTestId('diff-view').textContent).toContain('Giữ 48 giờ.');
    });
    const diff = screen.getByTestId('diff-view');
    expect(diff.querySelector('.diff-del')?.textContent).toContain('24 giờ');
    expect(diff.querySelector('.diff-add')?.textContent).toContain('48 giờ');
    expect(diff.textContent).toContain('bản 2 (rev2-aaa, Biên tập E)');
    const rows = screen.getAllByTestId('history-row').map((tr) => tr.textContent);
    expect(rows[0]).toContain('Biên tập E');
    expect(rows[0]).toContain('Quản trị');
    // Swapped by hand: the comparison follows.
    fireEvent.click(screen.getByLabelText('Bản 1 là bản mới'));
    fireEvent.click(screen.getByLabelText('Bản 2 là bản cũ'));
    await waitFor(() => {
      expect(screen.getByTestId('diff-view').querySelector('.diff-add')?.textContent).toContain('24 giờ');
    });
  });

  it('brings an earlier text back as a draft and asks before giving one up', async () => {
    const made: DraftInfo = draft({ id: 'dr2', restored_from: revision(1).revision_id });
    const restore = vi.fn<KnowledgeClient['restore']>().mockResolvedValue(ok(made));
    const { props } = open(client({ restore }), DOC, 'history');
    // The published revision itself has no such button, also when the row of
    // the library is still the one before the last publication.
    const buttons = await screen.findAllByTestId('history-restore');
    expect(buttons.map((button) => button.closest('tr')?.getAttribute('data-number'))).toEqual(['1']);
    fireEvent.click(screen.getByTestId('history-restore'));
    await waitFor(() => {
      expect(props.onRestored).toHaveBeenCalledWith(made);
    });
    expect(restore).toHaveBeenCalledWith('p1', 'd1', revision(1).revision_id, null);

    cleanup();
    const mine = { draft: draft({ id: 'dr1', etag: 'mine' }), job: null };
    const again = open(client({ restore }), { ...head, my_draft: mine }, 'history');
    fireEvent.click(await screen.findByTestId('history-restore'));
    expect(restore).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId('restore-ask').textContent).toContain('không lấy lại được');
    fireEvent.click(screen.getByTestId('restore-discard'));
    await waitFor(() => {
      expect(again.props.onRestored).toHaveBeenCalled();
    });
    expect(restore).toHaveBeenLastCalledWith('p1', 'd1', revision(1).revision_id, 'mine');
  });

  it('opens no text of a withdrawn document', async () => {
    const revisionText = vi.fn<KnowledgeClient['revisionText']>();
    open(client({ revisionText }), { ...head, state: 'withdrawn', can_write: false, channels: [] }, 'history');
    await screen.findByTestId('history-table');
    expect(screen.queryByTestId('history-restore')).toBeNull();
    expect(revisionText).not.toHaveBeenCalled();
  });
});

describe('management', () => {
  const admin = { ...DOC, can_withdraw: true, channels: ['chatgpt'] };

  it('opens one channel without closing the other', async () => {
    const setChannels = vi.fn<KnowledgeClient['setChannels']>().mockResolvedValue(err(403, 'channel_not_enabled'));
    const { props } = open(fakeKnowledge({ setChannels }), admin, 'manage');
    expect(screen.getByLabelText<HTMLInputElement>('ChatGPT').checked).toBe(true);
    fireEvent.click(screen.getByLabelText('Claude cloud'));
    expect((await screen.findByTestId('manage-error')).textContent).toContain('chưa mở kênh');
    expect(setChannels).toHaveBeenCalledWith('p1', 'd1', ['chatgpt', 'claude_cloud']);
    expect(props.onChanged).toHaveBeenCalled();
  });

  it('withdraws only with a reason, after saying what else is hidden', async () => {
    const withdraw = vi.fn<KnowledgeClient['withdraw']>().mockResolvedValue(ok(DOC));
    const seen = report({
      approved: profile({ supersedes: { id: 'd3', path: 'business/cu.md' } }),
      required_by: [{ id: 'd2', path: 'business/v2.md' }],
    });
    open(fakeKnowledge({ profile: () => Promise.resolve(ok(seen)), withdraw }), admin, 'manage');
    expect((await screen.findByTestId('withdraw-old')).textContent).toContain('không tự có hiệu lực lại');
    expect(screen.getByTestId('withdraw-required').textContent).toContain('business/v2.md');
    expect(screen.getByTestId('withdraw')).toHaveProperty('disabled', true);
    fill('Lý do', 'Sai quy định');
    fireEvent.click(screen.getByTestId('withdraw'));
    expect(withdraw).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId('withdraw-confirm'));
    await waitFor(() => {
      expect(withdraw).toHaveBeenCalledWith('p1', 'd1', 'etag-d1', 'Sai quy định');
    });
  });
});
