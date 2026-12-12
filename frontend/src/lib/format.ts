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

// ---- plain-language helpers for non-technical readers ----

const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

/** "2026-12-15" -> "15 Dec 2026". Unparseable input is returned unchanged. */
export function formatDay(date: string | null | undefined): string {
  const m = /^(\d{4})-(\d{2})-(\d{2})/.exec(date ?? '');
  if (!m) return date ?? 'Unknown';
  return `${Number(m[3])} ${MONTHS[Number(m[2]) - 1] ?? m[2]} ${m[1]}`;
}

/** A readable local time such as "12 Dec, 16:37". Never shows seconds or a zone code. */
export function friendlyTime(iso: string | null | undefined): string {
  if (!iso) return 'not yet';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return 'not yet';
  const day = `${d.getDate()} ${MONTHS[d.getMonth()]}`;
  const hh = String(d.getHours()).padStart(2, '0');
  const mm = String(d.getMinutes()).padStart(2, '0');
  return `${day}, ${hh}:${mm}`;
}

/** A pickup or similar claim as a sentence fragment: "09:30 on 15 Dec 2026 (Europe/Paris)". */
export function claimWhen(c: { date?: string | null; time?: string | null; timezone?: string | null; value?: string | null }): string {
  if (c.time && c.date) return `${c.time} on ${formatDay(c.date)}${c.timezone ? ` (${c.timezone})` : ''}`;
  return c.value ?? 'Unknown';
}

const TIER_TEXT: Record<string, string> = {
  EXACT_ORDER_LEVEL: 'Exact match to the booking',
  SUPPORTED_PARTIAL: 'Partly supported',
};
/** The evidence tier in words. Unknown codes are humanised, never hidden. */
export function tierText(t: string | null | undefined): string {
  if (!t) return 'Not stated';
  return TIER_TEXT[t] ?? humanize(t.toLowerCase());
}

const SOURCE_ERROR_TEXT: Record<string, string> = {
  provider_unavailable: "We couldn't reach this source, so figures from it may be out of date.",
  login_required: 'This source needs a fresh sign-in before we can read it.',
  blocked: 'This source is blocking our access.',
};
/** A failed source in words. Falls back to the original text rather than inventing a reason. */
export function plainSourceError(code: string | null | undefined): string | null {
  if (!code) return null;
  return SOURCE_ERROR_TEXT[code] ?? humanize(code);
}

const CASE_PLAIN: Record<string, string> = {
  pickup: 'Two sources give different pickup times. Decide which one is right.',
  unit_meaning: "The supplier's invoice counts in “units”. Decide what one unit means.",
  grouped_bill: 'One supplier invoice covers more than one booking. Decide which part belongs to which booking.',
  duplicate_bundle: 'Some rows may describe the same service. Decide which ones count.',
  invoice_mismatch: "The supplier's invoice differs from the agreed amount. Review the evidence and prepare a question for the supplier.",
  identity: 'Check that an invoice line belongs to the right booking.',
};
/** One plain sentence for what a case is asking the reader to do, by case kind. */
export function casePlain(kind: string | null | undefined): string | null {
  return (kind && CASE_PLAIN[kind]) || null;
}
