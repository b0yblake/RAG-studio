import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it } from 'vitest';

import { MarkdownPreview, parseBlocks } from './markdown.tsx';

afterEach(cleanup);

describe('MarkdownPreview', () => {
  it('renders headings, lists, code and inline marks', () => {
    render(
      <MarkdownPreview
        source={'# Đối soát\n\nGiao dịch **nội bộ** xử lý sau `24 giờ`.\n\n- một\n- hai\n\n```sql\nSELECT 1;\n```\n'}
      />,
    );
    const preview = screen.getByTestId('markdown-preview');
    expect(preview.querySelector('h3')?.textContent).toBe('Đối soát');
    expect(preview.querySelector('strong')?.textContent).toBe('nội bộ');
    expect(preview.querySelector('p code')?.textContent).toBe('24 giờ');
    expect([...preview.querySelectorAll('li')].map((li) => li.textContent)).toEqual(['một', 'hai']);
    expect(preview.querySelector('pre code')?.textContent).toBe('SELECT 1;');
  });

  it('never interprets HTML from the document', () => {
    render(<MarkdownPreview source={'<script>alert(1)</script>\n\n<img src=x onerror=alert(1)>\n\n[link](javascript:alert(1))'} />);
    const preview = screen.getByTestId('markdown-preview');
    expect(preview.querySelector('script, img, a')).toBeNull();
    expect(preview.textContent).toContain('<script>alert(1)</script>');
  });

  it('keeps fenced content as text and says when there is nothing', () => {
    expect(parseBlocks('```\n# not a heading\n```')).toEqual([{ kind: 'code', lang: '', lines: ['# not a heading'] }]);
    render(<MarkdownPreview source="" />);
    expect(screen.getByText('Chưa có nội dung.')).toBeTruthy();
  });
});
