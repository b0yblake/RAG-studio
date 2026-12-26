// Test helpers: rows and a scripted LibraryClient. Not used by the app.

import type { Outcome } from './api.ts';
import type { KnowledgeClient, Profile, ProfileReport, Revision } from './knowledge/knowledgeApi.ts';
import type { DraftInfo, JobInfo, LibraryClient, LibraryData, ListedDocument } from './libraryApi.ts';

export function row(over: Partial<ListedDocument> & { id: string; path: string }): ListedDocument {
  return {
    media_type: 'text/markdown',
    restricted: false,
    kind: null,
    state: 'active',
    etag: `etag-${over.id}`,
    head: {
      revision_id: `rev-${over.id}-1-aaaaaaaa`,
      author_id: 'u-a',
      size: 10,
      source: 'web',
      git: null,
      restored_from: null,
      published_at: '2026-12-19T10:00:00.000Z',
    },
    updated_at: '2026-12-19T10:00:00.000Z',
    head_author_name: 'Biên tập A',
    can_write: false,
    can_withdraw: false,
    profile: null,
    channels: null,
    my_draft: null,
    ...over,
  };
}

export function lib(projectId: string, documents: ListedDocument[], over: Partial<LibraryData> = {}): LibraryData {
  return { project_id: projectId, role: 'reader', can_create: false, documents, ...over };
}

export function draft(over: Partial<DraftInfo> & { id: string }): DraftInfo {
  return { document_id: 'd1', base_revision_id: 'rev-d1-1-aaaaaaaa', etag: `detag-${over.id}`, state: 'open', source: 'web', git: null, restored_from: null, ...over };
}

export function job(over: Partial<JobInfo> & { id: string }): JobInfo {
  return { state: 'queued', error_code: null, revision_id: null, ...over };
}

export const ok = <T>(value: T): Outcome<T> => ({ ok: true, value });

export function err<T>(status: number, code: string, error: Record<string, unknown> = {}): Outcome<T> {
  return { ok: false, status, code, error: { code, ...error } };
}

export const network = <T>(): Outcome<T> => ({ ok: false, status: 0, code: 'network', error: {} });

/** A client whose every method fails with a network error unless given. */
export function fakeClient(over: Partial<LibraryClient> = {}): LibraryClient {
  return {
    list: () => Promise.resolve({ kind: 'offline' }),
    open: () => Promise.resolve(network()),
    search: () => Promise.resolve(network()),
    createDocument: () => Promise.resolve(network()),
    startDraft: () => Promise.resolve(network()),
    openDraft: () => Promise.resolve(network()),
    saveDraft: () => Promise.resolve(network()),
    publish: () => Promise.resolve(network()),
    job: () => Promise.resolve(network()),
    cancelJob: () => Promise.resolve(network()),
    ...over,
  };
}

export function profile(over: Partial<Profile> = {}): Profile {
  return {
    id: 'pr1',
    kind: 'business',
    code: 'PAY-RET',
    scope: 'toàn dự án',
    owner: { id: 'u-a', name: 'Biên tập A', active: true },
    source: 'Biên bản 12/2026',
    tests: '',
    effective_from: '2026-01-01T00:00:00Z',
    effective_to: null,
    supersedes: null,
    requires: [],
    checked: [],
    state: 'approved',
    proposed_by: 'Biên tập A',
    proposed_at: '2026-12-20T10:00:00.000Z',
    decided_by: 'Quản trị',
    decided_at: '2026-12-20T11:00:00.000Z',
    reason: null,
    ...over,
  };
}

export function report(over: Partial<ProfileReport> = {}): ProfileReport {
  return {
    etag: 'P1',
    kind: null,
    approved: null,
    proposed: null,
    history: [],
    standing: null,
    replaced_by: null,
    required_by: [],
    can_propose: true,
    can_decide: false,
    ...over,
  };
}

export function revision(number: number, over: Partial<Revision> = {}): Revision {
  return {
    revision_id: `rev${String(number)}-aaaaaaaa`,
    number,
    state: 'superseded',
    author_name: 'Biên tập A',
    publisher_name: 'Biên tập A',
    published_at: '2026-12-19T10:00:00.000Z',
    source: 'web',
    git: null,
    restored_from: null,
    ...over,
  };
}

/** The same for profiles, history and management. */
export function fakeKnowledge(over: Partial<KnowledgeClient> = {}): KnowledgeClient {
  return {
    profile: () => Promise.resolve(network()),
    propose: () => Promise.resolve(network()),
    decide: () => Promise.resolve(network()),
    history: () => Promise.resolve(network()),
    revisionText: () => Promise.resolve(network()),
    restore: () => Promise.resolve(network()),
    withdraw: () => Promise.resolve(network()),
    setChannels: () => Promise.resolve(network()),
    members: () => Promise.resolve(network()),
    ...over,
  };
}

/** A promise resolved from the outside. */
export function deferred<T>() {
  let resolve: (value: T) => void = () => undefined;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

export function setVisibility(state: 'visible' | 'hidden') {
  Object.defineProperty(document, 'visibilityState', { value: state, configurable: true });
  document.dispatchEvent(new Event('visibilitychange'));
}
