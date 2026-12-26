import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { Outcome } from '../api.ts';
import type { ProjectSummary } from '../session.ts';
import { deferred, err, network, ok, setVisibility } from '../testFakes.ts';
import { EvaluationPage, MEASURE_POLL_MS } from './EvaluationPage.tsx';
import { type Measurements, type MeasurementsClient, parseMeasurements } from './measurementsApi.ts';
import { REPLY } from './reply.fixture.ts';

beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  cleanup();
  setVisibility('visible');
  vi.useRealTimers();
});

const P1: ProjectSummary = { id: 'p1', name: 'Thanh toán', role: 'project_admin' };
const P2: ProjectSummary = { id: 'p2', name: 'Kho vận', role: 'project_admin' };

function data(over: Partial<Measurements> = {}): Measurements {
  const value = parseMeasurements(REPLY);
  if (value === null) throw new Error('the fixture is not a valid reply');
  return { ...value, ...over };
}

async function show(read: MeasurementsClient['read'], projects: ProjectSummary[] = [P1]) {
  const props = { onSessionLost: vi.fn(), onProjectLost: vi.fn() };
  const client = { read: vi.fn(read) };
  render(<EvaluationPage client={client} projects={projects} {...props} />);
  await act(async () => {
    await vi.advanceTimersByTimeAsync(0);
  });
  return { client, ...props };
}

const cell = (within_: HTMLElement, name: string) =>
  within_.querySelector(`[data-cell="${name}"]`)?.textContent ?? null;
/** The number a cell shows, read back from its Vietnamese spelling. */
const figure = (text: string | null) => Number((text ?? 'x').replaceAll('.', '').replace(',', '.'));

describe('the measurements page', () => {
  it('shows every figure of the reply, row by row and step by step', async () => {
    await show(() => Promise.resolve(ok(data())));
    const rows = screen.getAllByTestId('answer');
    expect(rows).toHaveLength(REPLY.answers.length);
    const groups = screen.getAllByTestId('steps');
    REPLY.answers.forEach((answer, i) => {
      const [row, group] = [rows[i], groups[i]];
      if (row === undefined || group === undefined) throw new Error('row missing');
      const total = answer.steps.find((step) => step.step === 'total');
      expect(figure(cell(row, 'calls'))).toBe(answer.calls);
      expect(figure(cell(row, 'passages'))).toBe(answer.passages);
      expect(figure(cell(row, 'bytes'))).toBe(answer.response_bytes);
      expect(figure(cell(row, 'queries'))).toBe(answer.query_embeddings);
      expect(figure(cell(row, 'p50'))).toBe(total?.p50_ms);
      expect(figure(cell(row, 'p95'))).toBe(total?.p95_ms);
      const steps = within(group).getAllByTestId('step');
      expect(steps.map((step) => step.dataset['step'])).toEqual(answer.steps.map((step) => step.step));
      answer.steps.forEach((step, n) => {
        const line = steps[n];
        if (line === undefined) throw new Error('step missing');
        expect(figure(cell(line, 'p50'))).toBeCloseTo(step.p50_ms, 1);
        expect(figure(cell(line, 'p95'))).toBeCloseTo(step.p95_ms, 1);
        expect(Math.abs(figure(cell(line, 'max')) - step.max_ms)).toBeLessThanOrEqual(0.051);
      });
    });
    const failures = screen.getAllByTestId('failure');
    expect(failures[0]?.textContent).toContain('gọi quá nhanh hoặc quá nhiều lượt chưa xong');
    expect(failures.map((row) => [row.dataset['code'], figure(cell(row, 'calls'))])).toEqual(
      REPLY.failures.map((row) => [row.code, row.calls]),
    );
    expect(screen.getByTestId('measured-for').textContent).toContain('123 phút');
  });

  it('tells hybrid, fallback, further reading, cold and warm models apart', async () => {
    await show(() => Promise.resolve(ok(data())));
    const row = (key: string) => {
      const found = screen.getAllByTestId('answer').find((item) => item.dataset['row'] === key);
      if (found === undefined) throw new Error(`no row ${key}`);
      return found;
    };
    expect(row('internal:search:hybrid').textContent).toContain('Tìm · từ khóa và vector');
    expect(cell(row('internal:search:hybrid'), 'notes')).toBe('đã xếp hạng lại 1.000, xếp hạng lại đang bận 234');
    expect(cell(row('internal:search:hybrid'), 'statuses')).toBe('có đoạn khớp 1.200, không có đoạn khớp 34');
    expect(row('internal:search:fallback').textContent).toContain('lùi về từ khóa');
    expect(cell(row('internal:search:fallback'), 'notes')).toBe('model nguội, đang nạp 5');
    expect(row('internal:get_chunk:more').textContent).toContain('Đọc thêm phần tiếp theo');
    expect(cell(row('web:status:'), 'notes')).toBe('—');
    expect(screen.getByTestId('embedding-state').textContent).toBe('Nóng, sẵn sàng');
    expect(screen.getByTestId('reranker-state').textContent).toBe('Nguội, đang nạp');
  });

  it('shows a code it does not know as it is', async () => {
    const [first] = data().answers;
    if (first === undefined) throw new Error('no row');
    await show(() =>
      Promise.resolve(ok(data({ answers: [{ ...first, mode: 'constructor', notes: { toString: 2 }, channel: 'new' }] }))),
    );
    const text = screen.getByTestId('answer').textContent;
    expect(text).toContain('search:constructor');
    expect(text).toContain('toString 2');
    expect(text).toContain('new');
  });

  it('says so when nothing was read yet', async () => {
    await show(() => Promise.resolve(ok(data({ answers: [], failures: [] }))));
    expect(screen.getByTestId('answers-empty')).toBeTruthy();
    expect(screen.getByTestId('failures-empty')).toBeTruthy();
    expect(screen.queryAllByTestId('steps')).toHaveLength(0);
  });

  it.each([
    [401, 'session_required', 'onSessionLost'],
    [403, 'role_required', 'onProjectLost'],
    [404, 'not_found', 'onProjectLost'],
  ] as const)('drops the figures when the Hub answers %i', async (status, code, called) => {
    let refused = false;
    const props = await show(() => Promise.resolve(refused ? err<Measurements>(status, code) : ok(data())));
    expect(screen.getByTestId('answers')).toBeTruthy();
    refused = true;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(MEASURE_POLL_MS);
    });
    expect(screen.queryByTestId('answers')).toBeNull();
    expect(screen.getByTestId('measure-gone')).toBeTruthy();
    expect(props[called]).toHaveBeenCalledTimes(1);
  });

  it('hides the figures while the Hub is out of reach and shows them again', async () => {
    const replies = [ok(data()), network<Measurements>(), ok(data())];
    await show(() => Promise.resolve(replies.shift() ?? network()));
    const poll = () =>
      act(async () => {
        await vi.advanceTimersByTimeAsync(MEASURE_POLL_MS);
      });
    await poll();
    expect(screen.queryByTestId('answers')).toBeNull();
    expect(screen.getByTestId('measure-failed').textContent).toContain('Không kết nối được Hub');
    await poll();
    expect(screen.getByTestId('answers')).toBeTruthy();
  });

  it('asks nothing while the page is hidden', async () => {
    const { client } = await show(() => Promise.resolve(ok(data())));
    setVisibility('hidden');
    await act(async () => {
      await vi.advanceTimersByTimeAsync(3 * MEASURE_POLL_MS);
    });
    expect(client.read).toHaveBeenCalledTimes(1);
  });

  it('drops a late reply for the project left behind', async () => {
    const slow = deferred<Outcome<Measurements>>();
    await show((id) => (id === 'p1' ? slow.promise : Promise.resolve(ok(data({ answers: [] })))), [P1, P2]);
    fireEvent.change(screen.getByTestId('measure-project'), { target: { value: 'p2' } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
      slow.resolve(ok(data()));
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(screen.getByTestId('answers-empty')).toBeTruthy();
    expect(screen.queryByTestId('answers')).toBeNull();
  });
});
