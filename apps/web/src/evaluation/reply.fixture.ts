// A reply of `GET P/measurements`, in the Hub's own spelling. Test data only.

const steps = (total: number) =>
  ['auth', 'queue', 'embedding', 'access', 'keyword', 'vector', 'rerank_queue', 'rerank', 'other', 'total'].map(
    (step, i) =>
      step === 'total'
        ? { step, p50_ms: total, p95_ms: total * 2, max_ms: total * 3 }
        : { step, p50_ms: i + 0.1, p95_ms: i + 0.5, max_ms: i + 1.25 },
  );

export const REPLY = {
  counted_seconds: 7380,
  recent: 200,
  models: { embedding: 'ready', reranker: 'loading' } as const,
  answers: [
    {
      channel: 'internal',
      tool: 'search',
      mode: 'hybrid',
      calls: 1234,
      passages: 3456,
      response_bytes: 7654321,
      query_embeddings: 1230,
      statuses: { ok: 1200, no_match: 34 },
      notes: { reranked: 1000, rerank_busy: 234 },
      timed: 200,
      steps: steps(812.5),
    },
    {
      channel: 'internal',
      tool: 'search',
      mode: 'fallback',
      calls: 5,
      passages: 12,
      response_bytes: 9000,
      query_embeddings: 0,
      statuses: { ok: 5 },
      notes: { model_loading: 5 },
      timed: 5,
      steps: steps(20.4),
    },
    {
      channel: 'internal',
      tool: 'get_chunk',
      mode: 'more',
      calls: 7,
      passages: 7,
      response_bytes: 21000,
      query_embeddings: 0,
      statuses: {},
      notes: {},
      timed: 7,
      steps: steps(3.2),
    },
    {
      channel: 'web',
      tool: 'status',
      calls: 40,
      passages: 0,
      response_bytes: 16000,
      query_embeddings: 0,
      statuses: {},
      notes: {},
      timed: 40,
      steps: steps(2),
    },
  ],
  failures: [
    { channel: 'internal', tool: 'search', code: 'rate_limited', calls: 9 },
    { channel: 'web', tool: 'get_chunk', code: 'chunk_not_found', calls: 1 },
  ],
};
