import { useCallback, useEffect, useState } from 'react';

import type { Outcome } from './api.ts';
import type { LoadedInfo, ModelState, ModelsClient, ModelsData, RerankingInfo } from './modelsApi.ts';

const ERRORS: Readonly<Record<string, string>> = {
  hash_mismatch: 'Tệp model trên Hub đã bị thay đổi (SHA-256 không khớp với lúc nhập).',
  file_missing: 'Thiếu tệp model trên Hub.',
  runtime_missing: 'Thiếu ONNX Runtime trên Hub.',
  runtime_failed: 'ONNX Runtime không dùng được. Nếu đổi sang runtime khác, hãy khởi động lại Hub.',
  model_load_failed: 'Không nạp được model.',
  probe_failed: 'Model không qua phép thử khi nạp.',
  rerank_thread: 'Không khởi động được luồng xếp hạng lại.',
  dimension_mismatch: 'Số chiều vector khác với manifest.',
  invalid_vector: 'Model trả vector không hợp lệ.',
  manifest_invalid: 'Manifest của model không hợp lệ.',
  license_not_approved: 'License của model chưa được duyệt.',
  model_not_found: 'Không còn model này trên Hub.',
  model_wrong_state: 'Trạng thái model đã thay đổi. Hãy tải lại danh sách.',
  operator_required: 'Chỉ người vận hành Hub được quản lý model.',
  network: 'Không kết nối được Hub.',
};

const STATE_LABELS: Readonly<Record<ModelState, string>> = {
  verified: 'Đã kiểm tra, chưa dùng',
  active: 'Đang dùng',
  retired: 'Đã ngừng',
};

function errorText(code: string): string {
  return ERRORS[code] ?? `Hub từ chối yêu cầu (${code}).`;
}

function loadedText(loaded: LoadedInfo): string {
  switch (loaded.state) {
    case 'ready':
      return 'Model đã nạp. Tìm kiếm dùng từ khóa và vector.';
    case 'loading':
      return 'Đang nạp model. Tạm thời tìm kiếm chỉ dùng từ khóa.';
    case 'failed':
      return `Không nạp được model: ${errorText(loaded.error_code ?? 'model_load_failed')} Tìm kiếm chỉ dùng từ khóa.`;
    case 'off':
      return 'Chưa có model được công bố. Tìm kiếm chỉ dùng từ khóa.';
  }
}

function rerankingText(reranking: RerankingInfo): string {
  switch (reranking.state) {
    case 'ready':
      return 'Đã nạp. Khi tìm bằng từ khóa và vector, các đoạn được đọc lại cùng câu tìm để chọn đoạn khớp nhất.';
    case 'loading':
      return 'Đang nạp. Tạm thời giữ thứ tự gộp từ khóa và vector.';
    case 'failed':
      return `Không nạp được: ${errorText(reranking.error_code ?? 'model_load_failed')} Tìm kiếm giữ thứ tự gộp từ khóa và vector.`;
    case 'off':
      return 'Chưa có model xếp hạng lại được công bố. Tìm kiếm giữ thứ tự gộp từ khóa và vector.';
  }
}

interface Row {
  id: string;
  name: string;
  state: ModelState;
  detail: string;
}

function ModelTable({
  rows,
  busy,
  testId,
  onPublish,
  onRetire,
}: {
  rows: Row[];
  busy: boolean;
  testId: string;
  onPublish: (id: string) => void;
  onRetire: (id: string) => void;
}) {
  return (
    <table className="documents" data-testid={`${testId}-list`}>
      <thead>
        <tr>
          <th>Model</th>
          <th>Trạng thái</th>
          <th>Chi tiết</th>
          <th>Thao tác</th>
        </tr>
      </thead>
      <tbody>
        {rows.map((row) => (
          <tr key={row.id} data-testid={`${testId}-${row.id}`}>
            <td>
              {row.name}
              <br />
              <code>{row.id}</code>
            </td>
            <td>{STATE_LABELS[row.state]}</td>
            <td>{row.detail}</td>
            <td className="row-actions">
              {row.state !== 'active' && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => {
                    onPublish(row.id);
                  }}
                >
                  Công bố
                </button>
              )}
              {row.state !== 'retired' && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => {
                    onRetire(row.id);
                  }}
                >
                  Ngừng dùng
                </button>
              )}
            </td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

export interface ModelsProps {
  client: ModelsClient;
  onSessionLost: () => void;
}

/** Embedding models and rerankers of the Hub, for operators: list, publish, retire. */
export function Models({ client, onSessionLost }: ModelsProps) {
  const [data, setData] = useState<ModelsData | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const handle = useCallback(
    <T,>(outcome: Outcome<T>): T | null => {
      if (outcome.ok) return outcome.value;
      if (outcome.status === 401) onSessionLost();
      setError(errorText(outcome.code));
      return null;
    },
    [onSessionLost],
  );

  const reload = useCallback(async () => {
    const value = handle(await client.list());
    if (value !== null) {
      setData(value);
      setError(null);
    }
  }, [client, handle]);

  useEffect(() => {
    let active = true;
    void client.list().then((outcome) => {
      if (!active) return;
      const value = handle(outcome);
      if (value !== null) setData(value);
    });
    return () => {
      active = false;
    };
  }, [client, handle]);

  const change = async (request: Promise<Outcome<unknown>>) => {
    setBusy(true);
    setError(null);
    const outcome = await request;
    const value = handle(outcome);
    setBusy(false);
    // The list is read again either way: another operator may have changed it.
    await reload();
    if (value === null && !outcome.ok) setError(errorText(outcome.code));
  };

  return (
    <section className="card" aria-labelledby="models-heading">
      <h2 id="models-heading">Model của Hub</h2>
      <p className="hint">
        Nhập model trên máy Hub bằng <code>rag-hub model import</code> (chỉ tệp cục bộ, kiểm SHA-256). Ở đây chỉ công
        bố hoặc ngừng model đã nhập.
      </p>
      {error !== null && (
        <p role="alert" className="offline">
          {error}
        </p>
      )}
      {data === null && error === null && <p role="status">Đang tải danh sách model…</p>}
      {data !== null && (
        <>
          <h3>Model embedding</h3>
          <p data-testid="model-loaded" className={data.loaded.state === 'ready' ? 'ready' : 'not-ready'}>
            {loadedText(data.loaded)}
          </p>
          {data.loaded.probe !== null && (
            <p data-testid="model-probe">
              Phép thử khi nạp: {data.loaded.probe.dimensions} chiều, câu liên quan{' '}
              {data.loaded.probe.related.toFixed(3)} &gt; câu không liên quan {data.loaded.probe.unrelated.toFixed(3)}.
            </p>
          )}
          {data.models.length === 0 ? (
            <p data-testid="model-empty">Chưa nhập model nào.</p>
          ) : (
            <ModelTable
              testId="model"
              busy={busy}
              rows={data.models.map((model) => ({
                ...model,
                detail: `${String(model.dimensions)} chiều · tối đa ${String(model.max_tokens)} token · ${model.pooling} · ${model.license} · ONNX Runtime ${model.runtime_version}`,
              }))}
              onPublish={(id) => void change(client.publish(id))}
              onRetire={(id) => void change(client.retire(id))}
            />
          )}

          <h3>Model xếp hạng lại</h3>
          <p className="hint">
            Không bắt buộc. Nhập trên máy Hub bằng <code>rag-hub reranker import</code>.
          </p>
          <p data-testid="reranking" className={data.reranking.state === 'ready' ? 'ready' : 'not-ready'}>
            {rerankingText(data.reranking)}
          </p>
          {data.reranking.state === 'ready' && (
            <p data-testid="reranking-counts">
              Từ khi Hub khởi động: {data.reranking.questions} lượt tìm được xếp hạng lại, {data.reranking.timeouts} lượt
              quá {(data.reranking.budget_ms / 1000).toLocaleString('vi-VN')} giây, {data.reranking.busy} lượt Hub bận,{' '}
              {data.reranking.failures} lượt lỗi. Các lượt không kịp vẫn có kết quả theo thứ tự gộp.
            </p>
          )}
          {data.rerankers.length === 0 ? (
            <p data-testid="reranker-empty">Chưa nhập model xếp hạng lại nào.</p>
          ) : (
            <ModelTable
              testId="reranker"
              busy={busy}
              rows={data.rerankers.map((reranker) => ({
                ...reranker,
                detail: `tối đa ${String(reranker.max_tokens)} token · ${reranker.license} · ONNX Runtime ${reranker.runtime_version}`,
              }))}
              onPublish={(id) => void change(client.publishReranker(id))}
              onRetire={(id) => void change(client.retireReranker(id))}
            />
          )}
          <button type="button" disabled={busy} onClick={() => void reload()}>
            Tải lại
          </button>
        </>
      )}
    </section>
  );
}
