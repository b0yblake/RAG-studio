import { describe, expect, it } from 'vitest';

import { bothClocks, toLocal, toUtc } from './times.ts';

describe('times', () => {
  it('goes to UTC and back to the second, whatever the zone of the machine', () => {
    for (const utc of ['2027-01-01T00:00:00Z', '2026-12-31T23:59:59Z', '2028-02-29T12:30:05Z']) {
      expect(toUtc(toLocal(utc))).toBe(utc);
    }
    const local = new Date(2027, 0, 1, 0, 0, 0);
    expect(toUtc('2027-01-01T00:00')).toBe(`${local.toISOString().slice(0, 19)}Z`);
  });

  it('refuses what is not a day of the calendar or not a time', () => {
    for (const bad of ['', '2027-02-30T00:00', '2027-02-29T00:00', '2027-13-01T00:00', '01/01/2027', '2027-01-01']) {
      expect(toUtc(bad)).toBeNull();
    }
    expect(toLocal(null)).toBe('');
    expect(toLocal('nonsense')).toBe('');
  });

  it('shows both clocks', () => {
    const text = bothClocks('2027-01-01T00:00:00Z');
    expect(text).toContain('(2027-01-01 00:00:00 UTC)');
    const day = new Date('2027-01-01T00:00:00Z');
    expect(text.startsWith(`${String(day.getDate()).padStart(2, '0')}/`)).toBe(true);
  });
});
