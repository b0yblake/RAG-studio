// Embedding models (L07-T01) and rerankers (L07-T04) of the Hub, for
// operators. The Web lists them and publishes or retires one; importing
// their files is done on the Hub with `rag-hub model import` or
// `rag-hub reranker import`, so no model file passes through the browser.
// Every reply is checked before it is shown.

import { type Api, type Outcome, type Reply, createApi, failure, isRecord } from './api.ts';

export type ModelState = 'verified' | 'active' | 'retired';
export type LoadedState = 'off' | 'loading' | 'ready' | 'failed';

export interface ModelInfo {
  id: string;
  name: string;
  state: ModelState;
  dimensions: number;
  max_tokens: number;
  pooling: string;
  license: string;
  revision: string;
  runtime_version: string;
  imported_at: string;
  published_at: string | null;
  retired_at: string | null;
}

export interface LoadedInfo {
  state: LoadedState;
  model_id: string | null;
  error_code: string | null;
  probe: { dimensions: number; related: number; unrelated: number } | null;
  modes: string[];
}

export interface RerankerInfo {
  id: string;
  name: string;
  state: ModelState;
  max_tokens: number;
  license: string;
  runtime_version: string;
}

/** What the running Hub does about reranking; the counts start with the Hub. */
export interface RerankingInfo {
  state: LoadedState;
  reranker_id: string | null;
  error_code: string | null;
  budget_ms: number;
  questions: number;
  timeouts: number;
  busy: number;
  failures: number;
}

export interface ModelsData {
  models: ModelInfo[];
  loaded: LoadedInfo;
  rerankers: RerankerInfo[];
  reranking: RerankingInfo;
}

export interface ModelChange {
  model: ModelInfo;
  loaded: LoadedInfo;
}

export interface RerankerChange {
  reranker: RerankerInfo;
  reranking: RerankingInfo;
}

export interface ModelsClient {
  list(): Promise<Outcome<ModelsData>>;
  publish(modelId: string): Promise<Outcome<ModelChange>>;
  retire(modelId: string): Promise<Outcome<ModelChange>>;
  publishReranker(rerankerId: string): Promise<Outcome<RerankerChange>>;
  retireReranker(rerankerId: string): Promise<Outcome<RerankerChange>>;
}

const MODEL_STATES: readonly ModelState[] = ['verified', 'active', 'retired'];
const LOADED_STATES: readonly LoadedState[] = ['off', 'loading', 'ready', 'failed'];

const str = (value: unknown): value is string => typeof value === 'string';
const num = (value: unknown): value is number => typeof value === 'number' && Number.isFinite(value);
const optStr = (value: unknown): string | null | undefined =>
  value === null || value === undefined ? null : str(value) ? value : undefined;

export function parseModel(value: unknown): ModelInfo | null {
  if (!isRecord(value)) return null;
  const { id, name, state, dimensions, max_tokens: maxTokens, pooling, license, revision } = value;
  const runtime = value['runtime_version'];
  const imported = value['imported_at'];
  const published = optStr(value['published_at']);
  const retired = optStr(value['retired_at']);
  if (
    !str(id) ||
    !str(name) ||
    !MODEL_STATES.includes(state as ModelState) ||
    !num(dimensions) ||
    !num(maxTokens) ||
    !str(pooling) ||
    !str(license) ||
    !str(revision) ||
    !str(runtime) ||
    !str(imported) ||
    published === undefined ||
    retired === undefined
  ) {
    return null;
  }
  return {
    id,
    name,
    state: state as ModelState,
    dimensions,
    max_tokens: maxTokens,
    pooling,
    license,
    revision,
    runtime_version: runtime,
    imported_at: imported,
    published_at: published,
    retired_at: retired,
  };
}

export function parseLoaded(value: unknown): LoadedInfo | null {
  if (!isRecord(value)) return null;
  const { state, modes } = value;
  const modelId = optStr(value['model_id']);
  const errorCode = optStr(value['error_code']);
  if (!LOADED_STATES.includes(state as LoadedState) || modelId === undefined || errorCode === undefined) return null;
  if (!Array.isArray(modes) || !modes.every(str)) return null;
  let probe: LoadedInfo['probe'] = null;
  if (value['probe'] !== null && value['probe'] !== undefined) {
    const raw = value['probe'];
    if (!isRecord(raw) || !num(raw['dimensions']) || !num(raw['related']) || !num(raw['unrelated'])) return null;
    probe = { dimensions: raw['dimensions'], related: raw['related'], unrelated: raw['unrelated'] };
  }
  return { state: state as LoadedState, model_id: modelId, error_code: errorCode, probe, modes: [...modes] };
}

export function parseReranker(value: unknown): RerankerInfo | null {
  if (!isRecord(value)) return null;
  const { id, name, state, max_tokens: maxTokens, license, runtime_version: runtime } = value;
  if (
    !str(id) ||
    !str(name) ||
    !MODEL_STATES.includes(state as ModelState) ||
    !num(maxTokens) ||
    !str(license) ||
    !str(runtime)
  ) {
    return null;
  }
  return { id, name, state: state as ModelState, max_tokens: maxTokens, license, runtime_version: runtime };
}

export function parseReranking(value: unknown): RerankingInfo | null {
  if (!isRecord(value)) return null;
  const { state, budget_ms: budget, questions, timeouts, busy, failures } = value;
  const rerankerId = optStr(value['reranker_id']);
  const errorCode = optStr(value['error_code']);
  if (
    !LOADED_STATES.includes(state as LoadedState) ||
    rerankerId === undefined ||
    errorCode === undefined ||
    !num(budget) ||
    !num(questions) ||
    !num(timeouts) ||
    !num(busy) ||
    !num(failures)
  ) {
    return null;
  }
  return {
    state: state as LoadedState,
    reranker_id: rerankerId,
    error_code: errorCode,
    budget_ms: budget,
    questions,
    timeouts,
    busy,
    failures,
  };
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

function parsed<T>(reply: Reply | null, parse: (body: unknown) => T | null): Outcome<T> {
  if (reply?.status !== 200) return failure(reply);
  const value = parse(reply.body);
  return value === null ? { ok: false, status: reply.status, code: 'bad_reply', error: {} } : { ok: true, value };
}

function parseChange(body: unknown): ModelChange | null {
  if (!isRecord(body)) return null;
  const model = parseModel(body['model']);
  const loaded = parseLoaded(body['loaded']);
  return model === null || loaded === null ? null : { model, loaded };
}

function parseRerankerChange(body: unknown): RerankerChange | null {
  if (!isRecord(body)) return null;
  const reranker = parseReranker(body['reranker']);
  const reranking = parseReranking(body['reranking']);
  return reranker === null || reranking === null ? null : { reranker, reranking };
}

const enc = encodeURIComponent;

export function createModelsClient(api: Api = createApi()): ModelsClient {
  return {
    async list() {
      const reply = await api.call('GET', '/api/v1/admin/models');
      return parsed(reply, (body) => {
        if (!isRecord(body)) return null;
        const models = parseList(body['models'], parseModel);
        const loaded = parseLoaded(body['loaded']);
        const rerankers = parseList(body['rerankers'], parseReranker);
        const reranking = parseReranking(body['reranking']);
        if (models === null || loaded === null || rerankers === null || reranking === null) return null;
        return { models, loaded, rerankers, reranking };
      });
    },

    async publish(modelId) {
      return parsed(await api.call('POST', `/api/v1/admin/models/${enc(modelId)}/publish`), parseChange);
    },

    async retire(modelId) {
      return parsed(await api.call('POST', `/api/v1/admin/models/${enc(modelId)}/retire`), parseChange);
    },

    async publishReranker(id) {
      return parsed(await api.call('POST', `/api/v1/admin/rerankers/${enc(id)}/publish`), parseRerankerChange);
    },

    async retireReranker(id) {
      return parsed(await api.call('POST', `/api/v1/admin/rerankers/${enc(id)}/retire`), parseRerankerChange);
    },
  };
}
