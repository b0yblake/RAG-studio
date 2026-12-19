// Line diff for "compare with the original" and conflict review (L04-T02).
// Myers' O((N+M)·D) algorithm on lines, after trimming the common start and
// end. Above `maxEdits` differences it gives up on alignment and shows the
// whole middle as removed then added: still correct, only less precise.

export type DiffOp = 'same' | 'add' | 'del';

export interface DiffLine {
  op: DiffOp;
  text: string;
  /** Line number in the old text (same, del). */
  oldLine: number | null;
  /** Line number in the new text (same, add). */
  newLine: number | null;
}

export function splitLines(text: string): string[] {
  if (text === '') return [];
  const lines = text.replace(/\r\n?/g, '\n').split('\n');
  if (lines[lines.length - 1] === '') lines.pop();
  return lines;
}

export function diffLines(oldText: string, newText: string, maxEdits = 4000): DiffLine[] {
  const a = splitLines(oldText);
  const b = splitLines(newText);
  let start = 0;
  while (start < a.length && start < b.length && a[start] === b[start]) start++;
  let endA = a.length;
  let endB = b.length;
  while (endA > start && endB > start && a[endA - 1] === b[endB - 1]) {
    endA--;
    endB--;
  }
  const out: DiffLine[] = [];
  for (let i = 0; i < start; i++) out.push({ op: 'same', text: a[i] ?? '', oldLine: i + 1, newLine: i + 1 });
  out.push(...middle(a, b, start, endA, endB, maxEdits));
  for (let i = endA, j = endB; i < a.length; i++, j++) {
    out.push({ op: 'same', text: a[i] ?? '', oldLine: i + 1, newLine: j + 1 });
  }
  return out;
}

function middle(a: string[], b: string[], start: number, endA: number, endB: number, maxEdits: number): DiffLine[] {
  const n = endA - start;
  const m = endB - start;
  const del = (i: number): DiffLine => ({ op: 'del', text: a[i] ?? '', oldLine: i + 1, newLine: null });
  const add = (j: number): DiffLine => ({ op: 'add', text: b[j] ?? '', oldLine: null, newLine: j + 1 });
  const fallback = () => {
    const lines: DiffLine[] = [];
    for (let i = start; i < endA; i++) lines.push(del(i));
    for (let j = start; j < endB; j++) lines.push(add(j));
    return lines;
  };
  if (n === 0 || m === 0) return fallback();

  const max = Math.min(n + m, maxEdits);
  const offset = max + 1;
  const v = new Int32Array(2 * max + 3);
  const trace: Int32Array[] = [];
  let found = false;
  for (let d = 0; d <= max && !found; d++) {
    trace.push(v.slice());
    for (let k = -d; k <= d; k += 2) {
      const down = k === -d || (k !== d && (v[offset + k - 1] ?? 0) < (v[offset + k + 1] ?? 0));
      let x = down ? (v[offset + k + 1] ?? 0) : (v[offset + k - 1] ?? 0) + 1;
      let y = x - k;
      while (x < n && y < m && a[start + x] === b[start + y]) {
        x++;
        y++;
      }
      v[offset + k] = x;
      if (x >= n && y >= m) {
        found = true;
        break;
      }
    }
  }
  if (!found) return fallback();

  // Walk the trace back from (n, m) to (0, 0).
  const lines: DiffLine[] = [];
  let x = n;
  let y = m;
  for (let d = trace.length - 1; d > 0; d--) {
    const row = trace[d] ?? v;
    const k = x - y;
    const down = k === -d || (k !== d && (row[offset + k - 1] ?? 0) < (row[offset + k + 1] ?? 0));
    const prevK = down ? k + 1 : k - 1;
    const prevX = row[offset + prevK] ?? 0;
    const prevY = prevX - prevK;
    while (x > prevX && y > prevY) {
      x--;
      y--;
      lines.push({ op: 'same', text: a[start + x] ?? '', oldLine: start + x + 1, newLine: start + y + 1 });
    }
    if (down) {
      y--;
      lines.push(add(start + y));
    } else {
      x--;
      lines.push(del(start + x));
    }
  }
  while (x > 0 && y > 0) {
    x--;
    y--;
    lines.push({ op: 'same', text: a[start + x] ?? '', oldLine: start + x + 1, newLine: start + y + 1 });
  }
  return lines.reverse();
}
