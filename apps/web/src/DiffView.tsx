import type { DiffLine } from './diff.ts';

/** Two texts side by side in one column: what went and what came. */
export function DiffView({ lines, oldLabel, newLabel }: { lines: DiffLine[]; oldLabel: string; newLabel: string }) {
  const changed = lines.some((line) => line.op !== 'same');
  return (
    <div className="diff" data-testid="diff-view">
      <p className="muted">
        <span className="del-mark">−</span> {oldLabel} · <span className="add-mark">+</span> {newLabel}
      </p>
      {!changed && <p data-testid="diff-empty">Không có khác biệt.</p>}
      <table>
        <tbody>
          {lines.map((line, index) => (
            <tr key={index} className={`diff-${line.op}`}>
              <td className="ln">{line.oldLine ?? ''}</td>
              <td className="ln">{line.newLine ?? ''}</td>
              <td className="mark">{line.op === 'add' ? '+' : line.op === 'del' ? '−' : ' '}</td>
              <td>
                <code>{line.text}</code>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
