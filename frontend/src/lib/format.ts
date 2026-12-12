const eur = new Intl.NumberFormat('en-IE', { style: 'currency', currency: 'EUR' });
const eurAbs = eur;

/** Cents to EUR. null/undefined is "Unknown", never €0.00. */
export function formatMoney(cents: number | null | undefined): string {
  if (cents === null || cents === undefined || Number.isNaN(cents)) return 'Unknown';
  return eur.format(cents / 100).replace(/^-/, '−');
}

/** Signed delta with an explicit sign (words and sign, not colour). */
export function formatSigned(cents: number | null | undefined): string {
  if (cents === null || cents === undefined) return 'Unknown';
  if (cents === 0) return '€0.00';
  const s = eurAbs.format(Math.abs(cents) / 100);
  return `${cents > 0 ? '+' : '−'}${s}`;
}

export function signedDelta(a: number | null, b: number | null): number | null {
  return a === null || b === null ? null : b - a;
}

/** UTC time at the source precision. Date-only stays date-only. */
export function formatTime(iso: string | null | undefined, precision?: string | null): string {
  if (!iso) return 'Unknown';
  if (precision === 'date' || /^\d{4}-\d{2}-\d{2}$/.test(iso)) return iso.slice(0, 10);
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return 'Unknown';
  const p = d.toISOString(); // 2026-12-12T10:58:00.000Z
  const base = `${p.slice(0, 10)} ${p.slice(11, 16)}`;
  if (precision === 'minute') return `${base} UTC`;
  return `${p.slice(0, 10)} ${p.slice(11, 19)} UTC`;
}

export function shortHash(h: string | null | undefined): string {
  if (!h) return 'none';
  return h.length > 12 ? `${h.slice(0, 8)}…` : h;
}

export function humanize(s: string | null | undefined): string {
  if (!s) return 'Unknown';
  const t = s.replace(/_/g, ' ');
  return t.charAt(0).toUpperCase() + t.slice(1);
}

/** Parse "840", "840.5" or "1,200.00" into cents. Returns null if not a valid amount. */
export function parseEuroToCents(input: string): number | null {
  const t = input.trim().replace(/[€\s,]/g, '');
  if (!/^\d+(\.\d{1,2})?$/.test(t)) return null;
  const [w, f = ''] = t.split('.');
  return Number(w) * 100 + Number((f + '00').slice(0, 2));
}

/** Writes are read-only whenever the view is not the live latest head. */
export function isReadOnly(freshness: string | null | undefined): boolean {
  return freshness === 'historical' || freshness === 'empty';
}

const DUE_TEXT: Record<string, string> = {
  settled: 'Settled',
  pending_not_due: 'Pending, not due',
  pending_overdue: 'Pending, overdue',
  pending_due_unknown: 'Pending, due date unknown',
};
export function dueText(due: string | null | undefined): string {
  return due ? (DUE_TEXT[due] ?? humanize(due)) : 'Unknown';
}
export function marginText(kind: string, cents: number | null): string {
  if (cents === null || kind === 'unknown') return 'Unknown';
  return `${humanize(kind)} ${formatMoney(cents)}`;
}
