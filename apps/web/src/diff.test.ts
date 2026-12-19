import { describe, expect, it } from 'vitest';

import { diffLines, splitLines } from './diff.ts';

const ops = (oldText: string, newText: string, max?: number) =>
  diffLines(oldText, newText, max).map((line) => `${line.op === 'same' ? ' ' : line.op === 'add' ? '+' : '-'}${line.text}`);

describe('diffLines', () => {
  it('shows nothing changed for equal texts, whatever the line endings', () => {
    expect(ops('a\r\nb\r\n', 'a\nb\n')).toEqual([' a', ' b']);
    expect(splitLines('')).toEqual([]);
  });

  it('marks the changed line of a retention rule', () => {
    const before = '# Đối soát\n\n## Nội bộ\nALPHA731 được xử lý sau 24 giờ.\n';
    const after = '# Đối soát\n\n## Nội bộ\nALPHA731 được xử lý sau 48 giờ.\n';
    expect(ops(before, after)).toEqual([
      ' # Đối soát',
      ' ',
      ' ## Nội bộ',
      '-ALPHA731 được xử lý sau 24 giờ.',
      '+ALPHA731 được xử lý sau 48 giờ.',
    ]);
  });

  it('aligns insertions and deletions in the middle with line numbers', () => {
    const lines = diffLines('a\nb\nc\nd\ne', 'a\nc\nx\nd\ne\nf');
    expect(lines.map((line) => [line.op, line.text, line.oldLine, line.newLine])).toEqual([
      ['same', 'a', 1, 1],
      ['del', 'b', 2, null],
      ['same', 'c', 3, 2],
      ['add', 'x', null, 3],
      ['same', 'd', 4, 4],
      ['same', 'e', 5, 5],
      ['add', 'f', null, 6],
    ]);
  });

  it('handles empty sides', () => {
    expect(ops('', 'x\ny')).toEqual(['+x', '+y']);
    expect(ops('x\ny', '')).toEqual(['-x', '-y']);
  });

  it('falls back to removed-then-added past the edit budget, still complete', () => {
    const lines = ops('a\nb\nc\nd', 'w\nx\ny\nz', 2);
    expect(lines).toEqual(['-a', '-b', '-c', '-d', '+w', '+x', '+y', '+z']);
  });

  it('rebuilds both texts from the diff', () => {
    const before = Array.from({ length: 200 }, (_, i) => `line ${String(i % 17)}`).join('\n');
    const after = Array.from({ length: 180 }, (_, i) => `line ${String((i * 3) % 17)}`).join('\n');
    const lines = diffLines(before, after);
    expect(lines.filter((l) => l.op !== 'add').map((l) => l.text)).toEqual(splitLines(before));
    expect(lines.filter((l) => l.op !== 'del').map((l) => l.text)).toEqual(splitLines(after));
  });
});
