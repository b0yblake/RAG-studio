// Picks documents by path out of those the library already shows.

import { useId, useState } from 'react';

import type { Named } from './knowledgeApi.ts';

export interface DocPickerProps {
  label: string;
  hint: string;
  /** What may be picked. */
  options: readonly Named[];
  picked: readonly Named[];
  /** At most this many. */
  max: number;
  testId: string;
  onChange: (picked: Named[]) => void;
}

export function DocPicker({ label, hint, options, picked, max, testId, onChange }: DocPickerProps) {
  const [text, setText] = useState('');
  const [unknown, setUnknown] = useState(false);
  const id = useId();
  const free = options.filter((option) => !picked.some((one) => one.id === option.id));
  const add = () => {
    const found = free.find((option) => option.path === text.trim());
    setUnknown(found === undefined);
    if (found === undefined) return;
    onChange([...picked, found]);
    setText('');
  };
  return (
    <fieldset data-testid={testId}>
      <legend>{label}</legend>
      <p className="muted" id={`${id}-hint`}>
        {hint}
      </p>
      {picked.length > 0 && (
        <ul className="picked">
          {picked.map((one) => (
            <li key={one.id}>
              <code>{one.path}</code>{' '}
              <button
                type="button"
                aria-label={`Bỏ ${one.path}`}
                onClick={() => {
                  onChange(picked.filter((other) => other.id !== one.id));
                }}
              >
                Bỏ
              </button>
            </li>
          ))}
        </ul>
      )}
      {picked.length < max && (
        <>
          <input
            list={`${id}-paths`}
            aria-label={label}
            aria-describedby={`${id}-hint`}
            value={text}
            placeholder="Gõ đường dẫn rồi chọn"
            onChange={(event) => {
              setText(event.target.value);
              setUnknown(false);
            }}
          />
          <datalist id={`${id}-paths`}>
            {free.map((option) => (
              <option key={option.id} value={option.path} />
            ))}
          </datalist>{' '}
          <button type="button" onClick={add} disabled={text.trim() === ''}>
            Thêm
          </button>
          {unknown && (
            <p role="alert" className="offline">
              Không có tài liệu nào chọn được với đường dẫn này.
            </p>
          )}
        </>
      )}
    </fieldset>
  );
}
