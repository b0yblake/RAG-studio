// Where the time of a project's reads went, as the Web sees it (L13-T01).
// For project admins; the Hub decides that (403), not this page.
//
// Every figure is checked before anything is shown: a missing or odd number
// is `bad_reply`, never a zero. The Hub sends counts and times only: no
// question, no text, no person and no document.

import { type Api, createApi, failure, isRecord, type Outcome } from '../api.ts';

export const MODEL_STATES = ['off', 'loading', 'ready', 'failed'] as const;
export type ModelState = (typeof MODEL_STATES)[number];

/** Milliseconds a step took over the latest answers. */
export interface StepTime {
  step: string;
  p50_ms: number;
  p95_ms: number;
  max_ms: number;
}

/** Answers of one tool in one mode on one channel, since the Hub started. */
export interface AnswerRow {
  channel: string;
  tool: string;
  /** Empty for a status, which has no mode. */
  mode: string;
  calls: number;
  passages: number;
  response_bytes: number;
  query_embeddings: number;
  statuses: Record<string, number>;
  notes: Record<string, number>;
  /** Answers the times are of: the latest ones only. */
  timed: number;
  steps: StepTime[];
}

export interface FailureRow {
  channel: string;
  tool: string;
  code: string;
  calls: number;
}

export interface Measurements {
  counted_seconds: number;
  recent: number;
  models: { embedding: ModelState; reranker: ModelState };
  answers: AnswerRow[];
  failures: FailureRow[];
}

export interface MeasurementsClient {
  read(projectId: string): Promise<Outcome<Measurements>>;
}

const str = (value: unknown): value is string => typeof value === 'string';
const count = (value: unknown): value is number => Number.isSafeInteger(value) && (value as number) >= 0;
const time = (value: unknown): value is number => Number.isFinite(value) && (value as number) >= 0;
const isState = (value: unknown): value is ModelState => MODEL_STATES.includes(value as ModelState);

function list<T>(value: unknown, parse: (item: unknown) => T | null): T[] | null {
  if (!Array.isArray(value)) return null;
  const items: T[] = [];
  for (const raw of value as unknown[]) {
    const item = parse(raw);
    if (item === null) return null;
    items.push(item);
  }
  return items;
}

function counts(value: unknown): Record<string, number> | null {
  if (!isRecord(value)) return null;
  const entries = Object.entries(value);
  return entries.every((entry): entry is [string, number] => count(entry[1])) ? Object.fromEntries(entries) : null;
}

function parseStep(value: unknown): StepTime | null {
  if (!isRecord(value)) return null;
  const { step, p50_ms: p50, p95_ms: p95, max_ms: max } = value;
  return str(step) && time(p50) && time(p95) && time(max) ? { step, p50_ms: p50, p95_ms: p95, max_ms: max } : null;
}

function parseAnswer(value: unknown): AnswerRow | null {
  if (!isRecord(value)) return null;
  const { channel, tool, mode = '', calls, passages, response_bytes: bytes, query_embeddings: queries, timed } = value;
  const statuses = counts(value['statuses']);
  const notes = counts(value['notes']);
  const steps = list(value['steps'], parseStep);
  if (!str(channel) || !str(tool) || !str(mode) || statuses === null || notes === null || steps === null) return null;
  if (!count(calls) || !count(passages) || !count(bytes) || !count(queries) || !count(timed)) return null;
  // The total is what the page leads with.
  if (!steps.some((item) => item.step === 'total')) return null;
  return {
    channel,
    tool,
    mode,
    calls,
    passages,
    response_bytes: bytes,
    query_embeddings: queries,
    statuses,
    notes,
    timed,
    steps,
  };
}

function parseFailure(value: unknown): FailureRow | null {
  if (!isRecord(value)) return null;
  const { channel, tool, code, calls } = value;
  return str(channel) && str(tool) && str(code) && count(calls) ? { channel, tool, code, calls } : null;
}

export function parseMeasurements(value: unknown): Measurements | null {
  if (!isRecord(value) || !isRecord(value['models'])) return null;
  const { counted_seconds: seconds, recent } = value;
  const { embedding, reranker } = value['models'];
  const answers = list(value['answers'], parseAnswer);
  const failures = list(value['failures'], parseFailure);
  if (!count(seconds) || !count(recent) || !isState(embedding) || !isState(reranker)) return null;
  if (answers === null || failures === null) return null;
  return { counted_seconds: seconds, recent, models: { embedding, reranker }, answers, failures };
}

export function createMeasurementsClient(api: Api = createApi()): MeasurementsClient {
  return {
    async read(projectId) {
      const reply = await api.call('GET', `/api/v1/projects/${encodeURIComponent(projectId)}/measurements`);
      if (reply?.status !== 200) return failure(reply);
      const value = parseMeasurements(reply.body);
      return value === null ? { ok: false, status: 200, code: 'bad_reply', error: {} } : { ok: true, value };
    },
  };
}
