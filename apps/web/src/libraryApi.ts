// Library, documents, drafts, publishing and search over the Hub's REST
// API (L04, PLAN 4.2). Every reply is checked before it is shown: a reply
// the Web cannot read is treated like no reply, never as data.

import { type Api, type Outcome, type Reply, createApi, failure, isRecord, unquote } from './api.ts';
import type { ProjectRole } from './session.ts';

export type JobState =
  | 'queued'
  | 'indexing'
  | 'validating'
  | 'published'
  | 'conflict'
  | 'failed'
  | 'cancelled';

export const PENDING_JOB_STATES: readonly JobState[] = ['queued', 'indexing', 'validating'];

/** Where a text came from (L11). */
export interface Origin {
  /** `web`, `sync` (a folder of a person's machine) or `rollback`. */
  source: string;
  /** The commit it was sent from; `modified` when the file differed from it. */
  git: { commit: string; modified: boolean | null } | null;
  /** The earlier revision whose text this is. */
  restored_from: string | null;
}

/** What the approved profile of a document says, on its row (L12). */
export interface RowProfile {
  code: string;
  scope: string;
  owner: Person;
  effective_from: string;
  effective_to: string | null;
  approved: boolean;
  /** A proposal waits for a decision; only told to people who may write it. */
  pending: boolean;
  /** How a published document stands now; `null` before that. */
  standing: Standing | null;
}

export interface Person {
  id: string;
  name: string;
  /** Still an active member of the project. */
  active: boolean;
}

export type Standing = 'in_effect' | 'scheduled' | 'expired' | 'replaced' | 'withheld';

export interface Head extends Origin {
  revision_id: string;
  author_id: string;
  size: number;
  published_at: string | null;
}

export interface JobInfo {
  id: string;
  state: JobState;
  error_code: string | null;
  revision_id: string | null;
}

export interface DraftInfo extends Origin {
  id: string;
  document_id: string;
  base_revision_id: string | null;
  etag: string;
  state: string;
}

export interface DocumentInfo {
  id: string;
  path: string;
  media_type: string;
  restricted: boolean;
  /** `business`, `api`, `adr`, `bug` or `uat`; such a document needs an approved profile. */
  kind: string | null;
  state: string;
  etag: string;
  head: Head | null;
  updated_at: string;
}

export interface ListedDocument extends DocumentInfo {
  head_author_name: string | null;
  can_write: boolean;
  can_withdraw: boolean;
  profile: RowProfile | null;
  /** Cloud channels it is shared with; `null` when the caller is not told. */
  channels: string[] | null;
  my_draft: { draft: DraftInfo; job: JobInfo | null } | null;
}

export interface LibraryData {
  project_id: string;
  role: ProjectRole;
  can_create: boolean;
  documents: ListedDocument[];
}

export type ListResult =
  | { kind: 'ok'; library: LibraryData; etag: string | null }
  | { kind: 'unchanged' }
  | { kind: 'gone' }
  | { kind: 'signed_out' }
  | { kind: 'offline' };

export interface Hit {
  doc_id: string;
  revision: string;
  path: string;
  heading: string;
  line_start: number;
  line_end: number;
  excerpt: string;
}

export interface SearchData {
  snapshot: string | null;
  hits: Hit[];
  warnings: string[];
}

export interface Opened {
  document: DocumentInfo;
  content: string | null;
}

// ------------------------------------------------------------- parsers ----

export const str = (value: unknown): value is string => typeof value === 'string';
export const optStr = (value: unknown): string | null | undefined =>
  value === null ? null : str(value) ? value : undefined;

export const JOB_STATES: readonly JobState[] = [
  'queued',
  'indexing',
  'validating',
  'published',
  'conflict',
  'failed',
  'cancelled',
];
const ROLES: readonly ProjectRole[] = ['project_admin', 'editor', 'reader'];

export function parseOrigin(value: Record<string, unknown>): Origin | null {
  const { source, git } = value;
  const restored = optStr(value['restored_from'] ?? null);
  if (!str(source) || restored === undefined) return null;
  if (git === undefined || git === null) return { source, git: null, restored_from: restored };
  if (!isRecord(git)) return null;
  const { commit, modified } = git;
  if (!str(commit) || (modified !== undefined && modified !== null && typeof modified !== 'boolean')) return null;
  return { source, git: { commit, modified: modified ?? null }, restored_from: restored };
}

function parseHead(value: unknown): Head | null | undefined {
  if (value === null) return null;
  if (!isRecord(value)) return undefined;
  const { revision_id: revision, author_id: author, size } = value;
  const published = optStr(value['published_at']);
  const origin = parseOrigin(value);
  if (!str(revision) || !str(author) || typeof size !== 'number' || published === undefined || origin === null) {
    return undefined;
  }
  return { ...origin, revision_id: revision, author_id: author, size, published_at: published };
}

export function parseJob(value: unknown): JobInfo | null {
  if (!isRecord(value)) return null;
  const { id, state } = value;
  const error = optStr(value['error_code']);
  const revision = optStr(value['revision_id']);
  if (!str(id) || !JOB_STATES.includes(state as JobState) || error === undefined || revision === undefined) {
    return null;
  }
  return { id, state: state as JobState, error_code: error, revision_id: revision };
}

export function parseDraft(value: unknown): DraftInfo | null {
  if (!isRecord(value)) return null;
  const { id, document_id: documentId, etag, state } = value;
  const base = optStr(value['base_revision_id']);
  const origin = parseOrigin(value);
  if (!str(id) || !str(documentId) || !str(etag) || !str(state) || base === undefined || origin === null) return null;
  return { ...origin, id, document_id: documentId, base_revision_id: base, etag, state };
}

export function parseDocument(value: unknown): DocumentInfo | null {
  if (!isRecord(value)) return null;
  const { id, path, media_type: media, restricted, state, etag, updated_at: updated } = value;
  const head = parseHead(value['head']);
  const kind = optStr(value['kind'] ?? null);
  if (
    kind === undefined ||
    !str(id) ||
    !str(path) ||
    !str(media) ||
    typeof restricted !== 'boolean' ||
    !str(state) ||
    !str(etag) ||
    !str(updated) ||
    head === undefined
  ) {
    return null;
  }
  return { id, path, media_type: media, restricted, kind, state, etag, head, updated_at: updated };
}

const STANDINGS: readonly Standing[] = ['in_effect', 'scheduled', 'expired', 'replaced', 'withheld'];

/** `undefined` when unreadable. */
export function parseStanding(value: unknown): Standing | null | undefined {
  if (value === null) return null;
  return STANDINGS.find((standing) => standing === value);
}

export function parsePerson(value: unknown): Person | null {
  if (!isRecord(value)) return null;
  const { id, name, active } = value;
  return str(id) && str(name) && typeof active === 'boolean' ? { id, name, active } : null;
}

function parseRowProfile(value: unknown): RowProfile | null | undefined {
  if (value === null || value === undefined) return null;
  if (!isRecord(value)) return undefined;
  const { code, scope, effective_from: from, approved, pending } = value;
  const owner = parsePerson(value['owner']);
  const to = optStr(value['effective_to']);
  const standing = parseStanding(value['standing']);
  if (
    !str(code) ||
    !str(scope) ||
    !str(from) ||
    typeof approved !== 'boolean' ||
    typeof pending !== 'boolean' ||
    owner === null ||
    to === undefined ||
    standing === undefined
  ) {
    return undefined;
  }
  return { code, scope, owner, effective_from: from, effective_to: to, approved, pending, standing };
}

function parseListed(value: unknown): ListedDocument | null {
  const document = parseDocument(value);
  if (document === null || !isRecord(value)) return null;
  const author = optStr(value['head_author_name']);
  const { can_write: canWrite, can_withdraw: canWithdraw } = value;
  const profile = parseRowProfile(value['profile']);
  const shared = value['channels'];
  if (author === undefined || typeof canWrite !== 'boolean' || typeof canWithdraw !== 'boolean') return null;
  if (profile === undefined || (shared !== undefined && !(Array.isArray(shared) && shared.every(str)))) return null;
  let mine: ListedDocument['my_draft'] = null;
  if (value['my_draft'] !== null) {
    const raw = value['my_draft'];
    if (!isRecord(raw)) return null;
    const draft = parseDraft(raw['draft']);
    const job = raw['job'] === null ? null : parseJob(raw['job']);
    if (draft === null || (raw['job'] !== null && job === null)) return null;
    mine = { draft, job };
  }
  return {
    ...document,
    head_author_name: author,
    can_write: canWrite,
    can_withdraw: canWithdraw,
    profile,
    channels: shared ?? null,
    my_draft: mine,
  };
}

export function parseLibrary(value: unknown): LibraryData | null {
  if (!isRecord(value) || !Array.isArray(value['documents'])) return null;
  const { project_id: projectId, role, can_create: canCreate } = value;
  if (!str(projectId) || !ROLES.includes(role as ProjectRole) || typeof canCreate !== 'boolean') return null;
  const documents: ListedDocument[] = [];
  for (const item of value['documents'] as unknown[]) {
    const row = parseListed(item);
    if (row === null) return null;
    documents.push(row);
  }
  return { project_id: projectId, role: role as ProjectRole, can_create: canCreate, documents };
}

export function parseSearch(value: unknown): SearchData | null {
  if (!isRecord(value) || !Array.isArray(value['hits']) || !Array.isArray(value['warnings'])) return null;
  const snapshot = optStr(value['snapshot']);
  if (snapshot === undefined) return null;
  const hits: Hit[] = [];
  for (const item of value['hits'] as unknown[]) {
    if (!isRecord(item) || !isRecord(item['locator'])) return null;
    const { doc_id: doc, revision, path, heading, excerpt } = item;
    const { line_start: start, line_end: end } = item['locator'];
    if (
      !str(doc) ||
      !str(revision) ||
      !str(path) ||
      !str(heading) ||
      !str(excerpt) ||
      typeof start !== 'number' ||
      typeof end !== 'number'
    ) {
      return null;
    }
    hits.push({ doc_id: doc, revision, path, heading, line_start: start, line_end: end, excerpt });
  }
  const warnings = (value['warnings'] as unknown[]).filter(str);
  return { snapshot, hits, warnings };
}

// -------------------------------------------------------------- client ----

export interface LibraryClient {
  /** The library; with `etag`, `unchanged` while nothing visible changed. */
  list(projectId: string, etag?: string | null): Promise<ListResult>;
  open(projectId: string, documentId: string): Promise<Outcome<Opened>>;
  search(projectId: string, query: string): Promise<Outcome<SearchData>>;
  createDocument(
    projectId: string,
    path: string,
    content: string,
    kind?: string | null,
  ): Promise<Outcome<{ document: DocumentInfo; draft: DraftInfo }>>;
  startDraft(projectId: string, documentId: string, content: string): Promise<Outcome<DraftInfo>>;
  openDraft(projectId: string, draftId: string): Promise<Outcome<{ draft: DraftInfo; content: string }>>;
  saveDraft(projectId: string, draftId: string, etag: string, content: string): Promise<Outcome<DraftInfo>>;
  publish(
    projectId: string,
    documentId: string,
    request: { documentEtag: string; draftId: string; baseRevisionId: string | null; key: string },
  ): Promise<Outcome<{ job: JobInfo; replayed: boolean }>>;
  job(projectId: string, jobId: string): Promise<Outcome<JobInfo>>;
  /** Cancels a job that has not finished; 409 `job_finished` when it has. */
  cancelJob(projectId: string, jobId: string): Promise<Outcome<JobInfo>>;
}

/** Shared by the pages that follow jobs. */
export async function cancelJob(api: Api, projectId: string, jobId: string): Promise<Outcome<JobInfo>> {
  const reply = await api.call('POST', `${projectPath(projectId)}/jobs/${enc(jobId)}/cancel`);
  return parsed(reply, 200, (body) => parseJob(field(body, 'job')));
}

export const enc = encodeURIComponent;
export const projectPath = (projectId: string) => `/api/v1/projects/${enc(projectId)}`;

export function parsed<T>(reply: Reply | null, ok: number, parse: (body: unknown, reply: Reply) => T | null): Outcome<T> {
  if (reply?.status !== ok) return failure(reply);
  const value = parse(reply.body, reply);
  return value === null ? { ok: false, status: reply.status, code: 'bad_reply', error: {} } : { ok: true, value };
}

export const field = (body: unknown, key: string): unknown => (isRecord(body) ? body[key] : undefined);

export function createLibraryClient(api: Api = createApi()): LibraryClient {
  return {
    async list(projectId, etag) {
      const headers: Record<string, string> = etag ? { 'If-None-Match': `"${etag}"` } : {};
      const reply = await api.call('GET', `${projectPath(projectId)}/documents`, { headers });
      if (reply === null) return { kind: 'offline' };
      if (reply.status === 304) return { kind: 'unchanged' };
      if (reply.status === 401) return { kind: 'signed_out' };
      if (reply.status === 404) return { kind: 'gone' };
      if (reply.status !== 200) return { kind: 'offline' };
      const library = parseLibrary(reply.body);
      return library === null ? { kind: 'offline' } : { kind: 'ok', library, etag: unquote(reply.etag) };
    },

    async open(projectId, documentId) {
      const reply = await api.call('GET', `${projectPath(projectId)}/documents/${enc(documentId)}`);
      return parsed(reply, 200, (body) => {
        const document = parseDocument(field(body, 'document'));
        const content = field(body, 'content');
        if (document === null || (content !== null && !str(content))) return null;
        return { document, content };
      });
    },

    async search(projectId, query) {
      const reply = await api.call('POST', `${projectPath(projectId)}/search`, { body: { query } });
      return parsed(reply, 200, parseSearch);
    },

    async createDocument(projectId, path, content, kind) {
      const body = kind === undefined || kind === null ? { path, content } : { path, content, kind };
      const reply = await api.call('POST', `${projectPath(projectId)}/documents`, { body });
      return parsed(reply, 201, (body) => {
        const document = parseDocument(field(body, 'document'));
        const draft = parseDraft(field(body, 'draft'));
        return document === null || draft === null ? null : { document, draft };
      });
    },

    async startDraft(projectId, documentId, content) {
      const reply = await api.call('POST', `${projectPath(projectId)}/documents/${enc(documentId)}/drafts`, {
        body: { content },
      });
      return parsed(reply, 201, (body) => parseDraft(field(body, 'draft')));
    },

    async openDraft(projectId, draftId) {
      const reply = await api.call('GET', `${projectPath(projectId)}/drafts/${enc(draftId)}`);
      return parsed(reply, 200, (body) => {
        const draft = parseDraft(field(body, 'draft'));
        const content = field(body, 'content');
        return draft === null || !str(content) ? null : { draft, content };
      });
    },

    async saveDraft(projectId, draftId, etag, content) {
      const reply = await api.call('PUT', `${projectPath(projectId)}/drafts/${enc(draftId)}`, {
        body: { content },
        headers: { 'If-Match': `"${etag}"` },
      });
      return parsed(reply, 200, (body) => parseDraft(field(body, 'draft')));
    },

    async publish(projectId, documentId, request) {
      const reply = await api.call('POST', `${projectPath(projectId)}/documents/${enc(documentId)}/publish`, {
        body: { draft_id: request.draftId, base_revision_id: request.baseRevisionId },
        headers: { 'If-Match': `"${request.documentEtag}"`, 'Idempotency-Key': request.key },
      });
      return parsed(reply, 202, (body) => {
        const job = parseJob(field(body, 'job'));
        return job === null ? null : { job, replayed: field(body, 'replayed') === true };
      });
    },

    async job(projectId, jobId) {
      const reply = await api.call('GET', `${projectPath(projectId)}/jobs/${enc(jobId)}`);
      return parsed(reply, 200, (body) => parseJob(field(body, 'job')));
    },

    cancelJob: (projectId, jobId) => cancelJob(api, projectId, jobId),
  };
}

/** A fresh key for one publish intent; retries of that intent reuse it. */
export function newPublishKey(): string {
  return `web-${crypto.randomUUID()}`;
}
