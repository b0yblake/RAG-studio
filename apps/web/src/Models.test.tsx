import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { Models } from './Models.tsx';
import type { LoadedInfo, ModelInfo, ModelsClient, ModelsData, RerankerInfo, RerankingInfo } from './modelsApi.ts';
import { err, network, ok } from './testFakes.ts';

afterEach(cleanup);

function model(over: Partial<ModelInfo> & { id: string }): ModelInfo {
  return {
    name: 'multilingual-e5-small',
    state: 'verified',
    dimensions: 384,
    max_tokens: 512,
    pooling: 'mean',
    license: 'MIT',
    revision: '614241f6',
    runtime_version: '1.31.0',
    imported_at: '2026-12-24T13:36:09Z',
    published_at: null,
    retired_at: null,
    ...over,
  };
}

const OFF: LoadedInfo = { state: 'off', model_id: null, error_code: null, probe: null, modes: ['keyword'] };
const READY: LoadedInfo = {
  state: 'ready',
  model_id: 'm1',
  error_code: null,
  probe: { dimensions: 384, related: 0.9152, unrelated: 0.8111 },
  modes: ['keyword', 'hybrid'],
};

const NO_RERANKING: RerankingInfo = {
  state: 'off',
  reranker_id: null,
  error_code: null,
  budget_ms: 2200,
  questions: 0,
  timeouts: 0,
  busy: 0,
  failures: 0,
};
const RERANKER: RerankerInfo = {
  id: 'r1',
  name: 'bge-reranker-v2-m3-int8',
  state: 'verified',
  max_tokens: 512,
  license: 'Apache-2.0',
  runtime_version: '1.31.0',
};

function listing(over: Partial<ModelsData>): ModelsData {
  return { models: [], loaded: OFF, rerankers: [], reranking: NO_RERANKING, ...over };
}

function fake(over: Partial<ModelsClient> = {}): ModelsClient {
  return {
    list: () => Promise.resolve(network()),
    publish: () => Promise.resolve(network()),
    retire: () => Promise.resolve(network()),
    publishReranker: () => Promise.resolve(network()),
    retireReranker: () => Promise.resolve(network()),
    ...over,
  };
}

describe('Models', () => {
  it('says searches use keywords only when the active model failed to load', async () => {
    const data = listing({
      models: [model({ id: 'm1', state: 'active' })],
      loaded: { state: 'failed', model_id: 'm1', error_code: 'hash_mismatch', probe: null, modes: ['keyword'] },
    });
    render(<Models client={fake({ list: () => Promise.resolve(ok(data)) })} onSessionLost={() => undefined} />);
    const loaded = await screen.findByTestId('model-loaded');
    expect(loaded.textContent).toContain('SHA-256 không khớp');
    expect(loaded.textContent).toContain('chỉ dùng từ khóa');
    expect(screen.queryByTestId('model-probe')).toBeNull();
  });

  it('shows the probe of a loaded model', async () => {
    const data = listing({ models: [model({ id: 'm1', state: 'active' })], loaded: READY });
    render(<Models client={fake({ list: () => Promise.resolve(ok(data)) })} onSessionLost={() => undefined} />);
    expect((await screen.findByTestId('model-probe')).textContent).toContain('0.915 > câu không liên quan 0.811');
    const row = screen.getByTestId('model-m1');
    expect(within(row).queryByRole('button', { name: 'Công bố' })).toBeNull();
    expect(within(row).getByRole('button', { name: 'Ngừng dùng' })).toBeTruthy();
  });

  it('publishes a verified model and reads the list again', async () => {
    let published = false;
    const list = vi.fn(() =>
      Promise.resolve(
        ok(
          published
            ? listing({ models: [model({ id: 'm1', state: 'active' })], loaded: READY })
            : listing({ models: [model({ id: 'm1' })] }),
        ),
      ),
    );
    const publish = vi.fn(() => {
      published = true;
      return Promise.resolve(ok({ model: model({ id: 'm1', state: 'active' }), loaded: READY }));
    });
    render(<Models client={fake({ list, publish })} onSessionLost={() => undefined} />);
    expect((await screen.findByTestId('model-loaded')).textContent).toContain('Chưa có model');
    fireEvent.click(screen.getByRole('button', { name: 'Công bố' }));
    await waitFor(() => {
      expect(screen.getByTestId('model-loaded').textContent).toContain('vector');
    });
    expect(publish).toHaveBeenCalledWith('m1');
    expect(list).toHaveBeenCalledTimes(2);
  });

  it('keeps the error of a refused publish after reloading', async () => {
    const data = listing({ models: [model({ id: 'm2' })] });
    render(
      <Models
        client={fake({
          list: () => Promise.resolve(ok(data)),
          publish: () => Promise.resolve(err(422, 'file_missing')),
        })}
        onSessionLost={() => undefined}
      />,
    );
    fireEvent.click(await screen.findByRole('button', { name: 'Công bố' }));
    expect((await screen.findByRole('alert')).textContent).toContain('Thiếu tệp model');
    expect(screen.getByTestId('model-loaded').textContent).toContain('Chưa có model');
  });

  it('publishes and retires a reranker and shows how often it was too late', async () => {
    let state: RerankerInfo['state'] = 'verified';
    const reranking = (): RerankingInfo =>
      state === 'active' ? { ...NO_RERANKING, state: 'ready', reranker_id: 'r1', questions: 7, timeouts: 2 } : NO_RERANKING;
    const list = () => Promise.resolve(ok(listing({ rerankers: [{ ...RERANKER, state }], reranking: reranking() })));
    const become = (next: RerankerInfo['state']) =>
      vi.fn<ModelsClient['publishReranker']>(() => {
        state = next;
        return Promise.resolve(ok({ reranker: { ...RERANKER, state }, reranking: reranking() }));
      });
    const publishReranker = become('active');
    const retireReranker = become('retired');
    render(<Models client={fake({ list, publishReranker, retireReranker })} onSessionLost={() => undefined} />);
    expect((await screen.findByTestId('reranking')).textContent).toContain('Chưa có model xếp hạng lại');
    expect(screen.queryByTestId('reranking-counts')).toBeNull();
    fireEvent.click(within(screen.getByTestId('reranker-r1')).getByRole('button', { name: 'Công bố' }));
    const counts = await screen.findByTestId('reranking-counts');
    expect(counts.textContent).toContain('7 lượt tìm được xếp hạng lại, 2 lượt quá 2,2 giây');
    expect(publishReranker).toHaveBeenCalledWith('r1');
    fireEvent.click(within(screen.getByTestId('reranker-r1')).getByRole('button', { name: 'Ngừng dùng' }));
    await waitFor(() => {
      expect(screen.queryByTestId('reranking-counts')).toBeNull();
    });
    expect(retireReranker).toHaveBeenCalledWith('r1');
  });

  it('says why the reranker is not in use and that searches still work', async () => {
    const data = listing({
      rerankers: [{ ...RERANKER, state: 'active' }],
      reranking: { ...NO_RERANKING, state: 'failed', reranker_id: 'r1', error_code: 'hash_mismatch' },
    });
    render(<Models client={fake({ list: () => Promise.resolve(ok(data)) })} onSessionLost={() => undefined} />);
    const text = (await screen.findByTestId('reranking')).textContent;
    expect(text).toContain('SHA-256 không khớp');
    expect(text).toContain('Tìm kiếm giữ thứ tự gộp');
  });

  it('hands a lost session back to the app', async () => {
    const lost = vi.fn();
    render(<Models client={fake({ list: () => Promise.resolve(err(401, 'unauthenticated')) })} onSessionLost={lost} />);
    await waitFor(() => {
      expect(lost).toHaveBeenCalled();
    });
  });
});
