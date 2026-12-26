// A project's index as the Web sees it (L08-T03). Two views with two
// scopes: the status any member may read covers only what that member may
// read; the runs, the whole-project totals and the read counters are for
// project admins, and the Hub decides that (403), not this page.
//
// Every reply is checked before anything is shown: a missing or odd number
// is `bad_reply`, never a zero.

import { type Api, createApi, failure, isRecord, type Outcome, type Reply } from './api.ts';
import { cancelJob, JOB_STATES, type JobInfo, type JobState } from './libraryApi.ts';

export type RunKind = 'publish' | 'rollback' | 'withdraw' | 'sync' | 'model';

/** What the signed-in person may read, and how it is searched now. */
export interface IndexStatus {
  snapshot: string | null;
  activated_at: string | null;
  /** `false` while a change to something in scope is still being indexed. */
  fresh: boolean;
  documents: number;
  chunks: number;
  modes: string[];
  warnings: string[];
}

export interface IndexRun {
  id: string;
  kind: RunKind;
  state: JobState;
  error_code: string | null;
  path: string | null;
  chunks: { total: number; new: number; reused: number; removed: number };
  vectors: { created: number; reused: number; failures: number; error_code: string | null };
  created_at: string;
  updated_at: string;
}

/** The whole project as it is served now, whatever the last run covered. */
export interface IndexTotals {
  snapshot_id: string | null;
  activated_at: string | null;
  documents: number;
  chunks: number;
  /** `null` when no embedding model is published. */
  vectors_pending: number | null;
  jobs_pending: number;
  sync_job_id: string | null;
}

export interface ToolReads {
  channel: string;
  tool: string;
  calls: number;
  errors: number;
  response_bytes: number;
  query_embeddings: number;
}

export interface IndexOverview {
  index: IndexTotals;
  runs: IndexRun[];
  usage: { counted_seconds: number; tools: ToolReads[] };
}

export interface IndexClient {
  status(projectId: string): Promise<Outcome<IndexStatus>>;
  overview(projectId: string): Promise<Outcome<IndexOverview>>;
  /** Syncs what is already published. `key` stays the same for a retry of one request. */
  sync(projectId: string, key: string): Promise<Outcome<{ jobId: string }>>;
  /** Cancels a run that has not finished; 409 `job_finished` when it has. */
  cancel(projectId: string, runId: string): Promise<Outcome<JobInfo>>;
}

const RUN_KINDS: readonly RunKind[] = ['publish', 'rollback', 'withdraw', 'sync', 'model'];

const str = (value: unknown): value is string => typeof value === 'string';
const optStr = (value: unknown): string | null | undefined =>
  value === null || typeof value === 'string' ? value : undefined;
const count = (value: unknown): value is number => Number.isSafeInteger(value) && (value as number) >= 0;

export function parseStatus(value: unknown): IndexStatus | null {
  if (!isRecord(value)) return null;
  const { fresh, documents, chunks, modes, warnings } = value;
  const snapshot = optStr(value['snapshot']);
  const activated = optStr(value['activated_at']);
  if (snapshot === undefined || activated === undefined || typeof fresh !== 'boolean') return null;
  if (!count(documents) || !count(chunks)) return null;
  if (!Array.isArray(modes) || !modes.every(str) || !Array.isArray(warnings) || !warnings.every(str)) return null;
  return {
    snapshot,
    activated_at: activated,
    fresh,
    documents,
    chunks,
    modes: [...modes],
    warnings: [...warnings],
  };
}

export function parseRun(value: unknown): IndexRun | null {
  if (!isRecord(value)) return null;
  const { id, kind, state, chunks, vectors, created_at: created, updated_at: updated } = value;
  const error = optStr(value['error_code']);
  const path = optStr(value['path']);
  if (!str(id) || !str(created) || !str(updated) || error === undefined || path === undefined) return null;
  if (!RUN_KINDS.includes(kind as RunKind) || !JOB_STATES.includes(state as JobState)) return null;
  if (!isRecord(chunks) || !isRecord(vectors)) return null;
  const { total, new: added, reused, removed } = chunks;
  const { created: made, reused: linked, failures } = vectors;
  const vectorError = optStr(vectors['error_code']);
  if (!count(total) || !count(added) || !count(reused) || !count(removed)) return null;
  if (!count(made) || !count(linked) || !count(failures) || vectorError === undefined) return null;
  return {
    id,
    kind: kind as RunKind,
    state: state as JobState,
    error_code: error,
    path,
    chunks: { total, new: added, reused, removed },
    vectors: { created: made, reused: linked, failures, error_code: vectorError },
    created_at: created,
    updated_at: updated,
  };
}

function parseTotals(value: unknown): IndexTotals | null {
  if (!isRecord(value)) return null;
  const { documents, chunks, vectors_pending: vectors, jobs_pending: jobs } = value;
  const snapshot = optStr(value['snapshot_id']);
  const activated = optStr(value['activated_at']);
  const syncJob = optStr(value['sync_job_id']);
  if (snapshot === undefined || activated === undefined || syncJob === undefined) return null;
  if (!count(documents) || !count(chunks) || !count(jobs) || (vectors !== null && !count(vectors))) return null;
  return {
    snapshot_id: snapshot,
    activated_at: activated,
    documents,
    chunks,
    vectors_pending: vectors,
    jobs_pending: jobs,
    sync_job_id: syncJob,
  };
}

function parseReads(value: unknown): ToolReads | null {
  if (!isRecord(value)) return null;
  const { channel, tool, calls, errors, response_bytes: bytes, query_embeddings: queries } = value;
  if (!str(channel) || !str(tool)) return null;
  if (!count(calls) || !count(errors) || !count(bytes) || !count(queries)) return null;
  return { channel, tool, calls, errors, response_bytes: bytes, query_embeddings: queries };
}

function parseList<T>(value: unknown, parse: (item: unknown) => T | null): T[] | null {
  if (!Array.isArray(value)) return null;
  const items: T[] = [];
  for (const raw of value as unknown[]) {
    const item = parse(raw);
    if (item === null) return null;
    items.push(item);
  }
  return items;
}

export function parseOverview(value: unknown): IndexOverview | null {
  if (!isRecord(value) || !isRecord(value['usage'])) return null;
  const index = parseTotals(value['index']);
  const runs = parseList(value['runs'], parseRun);
  const seconds = value['usage']['counted_seconds'];
  const tools = parseList(value['usage']['tools'], parseReads);
  if (index === null || runs === null || tools === null || !count(seconds)) return null;
  return { index, runs, usage: { counted_seconds: seconds, tools } };
}

function parsed<T>(reply: Reply | null, status: number, parse: (body: unknown) => T | null): Outcome<T> {
  if (reply?.status !== status) return failure(reply);
  const value = parse(reply.body);
  return value === null ? { ok: false, status: reply.status, code: 'bad_reply', error: {} } : { ok: true, value };
}

export function createIndexClient(api: Api = createApi()): IndexClient {
  const base = (projectId: string) => `/api/v1/projects/${encodeURIComponent(projectId)}`;
  return {
    async status(projectId) {
      return parsed(await api.call('GET', `${base(projectId)}/status`), 200, parseStatus);
    },

    async overview(projectId) {
      return parsed(await api.call('GET', `${base(projectId)}/index-runs`), 200, parseOverview);
    },

    async sync(projectId, key) {
      const reply = await api.call('POST', `${base(projectId)}/index-runs`, { headers: { 'Idempotency-Key': key } });
      return parsed(reply, 202, (body) => {
        const job = isRecord(body) ? body['job'] : null;
        return isRecord(job) && str(job['id']) ? { jobId: job['id'] } : null;
      });
    },

    cancel: (projectId, runId) => cancelJob(api, projectId, runId),
  };
}
