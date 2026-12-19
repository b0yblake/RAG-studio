// Markdown preview for the editor (L04-T02). A small, safe subset:
// headings, paragraphs, lists, quotes, fenced code, inline code, bold and
// italic. Text only ever becomes React text nodes: no HTML from the
// document is interpreted, and links are shown as text, never followed.

import type { ReactNode } from 'react';

function inline(text: string, keyBase: string): ReactNode[] {
  const out: ReactNode[] = [];
  const pattern = /(`[^`]+`|\*\*[^*]+\*\*|\*[^*\s][^*]*\*|_[^_\s][^_]*_)/g;
  let last = 0;
  let index = 0;
  for (const match of text.matchAll(pattern)) {
    const token = match[0];
    const at = match.index;
    if (at > last) out.push(text.slice(last, at));
    const key = `${keyBase}-${String(index++)}`;
    if (token.startsWith('`')) out.push(<code key={key}>{token.slice(1, -1)}</code>);
    else if (token.startsWith('**')) out.push(<strong key={key}>{token.slice(2, -2)}</strong>);
    else out.push(<em key={key}>{token.slice(1, -1)}</em>);
    last = at + token.length;
  }
  if (last < text.length) out.push(text.slice(last));
  return out;
}

type Block =
  | { kind: 'heading'; level: number; text: string }
  | { kind: 'paragraph'; lines: string[] }
  | { kind: 'list'; ordered: boolean; items: string[] }
  | { kind: 'quote'; lines: string[] }
  | { kind: 'code'; lang: string; lines: string[] };

export function parseBlocks(source: string): Block[] {
  const lines = source.replace(/\r\n?/g, '\n').split('\n');
  const blocks: Block[] = [];
  let i = 0;
  while (i < lines.length) {
    const line = lines[i] ?? '';
    const fence = /^(```|~~~)\s*(\S*)/.exec(line);
    if (fence) {
      const close = fence[1] ?? '```';
      const body: string[] = [];
      i++;
      while (i < lines.length && !(lines[i] ?? '').startsWith(close)) body.push(lines[i++] ?? '');
      i++;
      blocks.push({ kind: 'code', lang: fence[2] ?? '', lines: body });
      continue;
    }
    const heading = /^(#{1,6})\s+(.*)$/.exec(line);
    if (heading) {
      blocks.push({ kind: 'heading', level: (heading[1] ?? '#').length, text: (heading[2] ?? '').trim() });
      i++;
      continue;
    }
    const item = /^\s*([-*+]|\d+[.)])\s+(.*)$/.exec(line);
    if (item) {
      const ordered = /\d/.test(item[1] ?? '');
      const items: string[] = [];
      while (i < lines.length) {
        const next = /^\s*([-*+]|\d+[.)])\s+(.*)$/.exec(lines[i] ?? '');
        if (!next || /\d/.test(next[1] ?? '') !== ordered) break;
        items.push(next[2] ?? '');
        i++;
      }
      blocks.push({ kind: 'list', ordered, items });
      continue;
    }
    if (line.startsWith('>')) {
      const quoted: string[] = [];
      while (i < lines.length && (lines[i] ?? '').startsWith('>')) quoted.push((lines[i++] ?? '').replace(/^>\s?/, ''));
      blocks.push({ kind: 'quote', lines: quoted });
      continue;
    }
    if (line.trim() === '') {
      i++;
      continue;
    }
    const para: string[] = [];
    while (i < lines.length) {
      const next = lines[i] ?? '';
      if (next.trim() === '' || /^(#{1,6}\s|```|~~~|>|\s*([-*+]|\d+[.)])\s)/.test(next)) break;
      para.push(next);
      i++;
    }
    blocks.push({ kind: 'paragraph', lines: para });
  }
  return blocks;
}

export function MarkdownPreview({ source }: { source: string }) {
  const blocks = parseBlocks(source);
  if (blocks.length === 0) return <p className="muted">Chưa có nội dung.</p>;
  return (
    <div className="markdown" data-testid="markdown-preview">
      {blocks.map((block, index) => {
        const key = `b${String(index)}`;
        switch (block.kind) {
          case 'heading': {
            const level = Math.min(block.level + 2, 6);
            const Tag = `h${String(level)}` as 'h3';
            return <Tag key={key}>{inline(block.text, key)}</Tag>;
          }
          case 'paragraph':
            return <p key={key}>{inline(block.lines.join(' '), key)}</p>;
          case 'list': {
            const items = block.items.map((text, n) => <li key={`${key}-${String(n)}`}>{inline(text, `${key}-${String(n)}`)}</li>);
            return block.ordered ? <ol key={key}>{items}</ol> : <ul key={key}>{items}</ul>;
          }
          case 'quote':
            return <blockquote key={key}>{inline(block.lines.join(' '), key)}</blockquote>;
          case 'code':
            return (
              <pre key={key} data-lang={block.lang || undefined}>
                <code>{block.lines.join('\n')}</code>
              </pre>
            );
        }
      })}
    </div>
  );
}
