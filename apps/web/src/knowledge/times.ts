// Times a person types are on this machine's clock; the Hub keeps UTC to
// the second. Both are always shown, so nobody has to guess.

const two = (n: number) => String(n).padStart(2, '0');

/** `YYYY-MM-DDTHH:MM[:SS]` on this machine's clock as the Hub's UTC, or `null`. */
export function toUtc(local: string): string | null {
  const match = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})(?::(\d{2}))?$/.exec(local);
  if (match === null) return null;
  const [year = 0, month = 0, day = 0, hour = 0, minute = 0, second = 0] = match.slice(1).map((part) => Number(part || '0'));
  const at = new Date(year, month - 1, day, hour, minute, second);
  // A day that is not in the calendar would roll over to another one.
  if (at.getMonth() !== month - 1 || at.getDate() !== day) return null;
  return `${at.toISOString().slice(0, 19)}Z`;
}

/** The Hub's UTC as the value of a `datetime-local` field. */
export function toLocal(utc: string | null): string {
  if (utc === null) return '';
  const at = new Date(utc);
  if (Number.isNaN(at.getTime())) return '';
  const day = `${String(at.getFullYear()).padStart(4, '0')}-${two(at.getMonth() + 1)}-${two(at.getDate())}`;
  return `${day}T${two(at.getHours())}:${two(at.getMinutes())}:${two(at.getSeconds())}`;
}

/** Both clocks, e.g. `01/01/2027 07:00:00 (2027-01-01 00:00:00 UTC)`. */
export function bothClocks(utc: string): string {
  const local = toLocal(utc);
  const [day = '', time = ''] = local.split('T');
  const [year = '', month = '', date = ''] = day.split('-');
  return `${date}/${month}/${year} ${time} (${utc.replace('T', ' ').replace(/(\.\d+)?Z$/, '')} UTC)`;
}
