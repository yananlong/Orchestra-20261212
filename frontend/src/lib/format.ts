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

/**
 * Parse a typed euro amount into cents, or null when it is not clearly an amount.
 * Accepts "840", "840.5", "840,50" (comma as the decimal mark), "1,200", "1,200.50" and "1.200,50".
 * A comma followed by exactly one or two digits at the end is a decimal mark, never a thousands
 * separator, so "840,50" is €840.50 and not €84,050. Anything else ambiguous returns null.
 */
export function parseEuroToCents(input: string): number | null {
  const t = input.replace(/[€\s\u00a0]/g, '');
  let whole: string;
  let frac = '';
  if (/^\d+(\.\d{1,2})?$/.test(t)) {
    [whole, frac = ''] = t.split('.');
  } else if (/^\d+,\d{1,2}$/.test(t)) {
    [whole, frac] = t.split(',');
  } else if (/^[1-9]\d{0,2}(,\d{3})+(\.\d{1,2})?$/.test(t)) {
    [whole, frac = ''] = t.replace(/,/g, '').split('.');
  } else if (/^[1-9]\d{0,2}(\.\d{3})+,\d{1,2}$/.test(t)) {
    const [w, f] = t.replace(/\./g, '').split(',');
    whole = w;
    frac = f;
  } else {
    return null;
  }
  return Number(whole) * 100 + Number((frac + '00').slice(0, 2));
}

/**
 * The single rule for "can this view be changed?". Writes are off whenever the loaded view is not
 * the live latest head. The server decides this through `freshness`; a ?snapshot= in the address
 * only asks for a saved version, and if that version is the latest one the view stays editable.
 */
export function isReadOnly(freshness: string | null | undefined): boolean {
  return freshness === 'historical' || freshness === 'empty';
}

/** Written state for figures shown while a source is stale: when they were last captured. */
export function staleAsOfText(capturedAt: string | null | undefined): string {
  const when = capturedAt ? `As of ${friendlyTime(capturedAt)}` : 'Last update unknown';
  return `${when} — some sources could not be read, so these figures may be out of date.`;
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

/** A time shown to the operator in Europe/London whatever the browser's zone, such as "18:20 on 12 Dec". */
export function londonTime(iso: string | null | undefined): string {
  if (!iso) return 'not yet';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return 'not yet';
  const parts = new Intl.DateTimeFormat('en-GB', {
    timeZone: 'Europe/London', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit', hourCycle: 'h23',
  }).formatToParts(d);
  const t = (type: string) => parts.find((p) => p.type === type)?.value ?? '';
  return `${t('hour')}:${t('minute')} on ${Number(t('day'))} ${t('month')}`;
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
  ...errorGroup(
    ['row_count', 'unexpected_row_count', 'duplicate_row', 'missing_table', 'ambiguous_table'],
    'The last read of this source had a different number of rows than expected, so it was not accepted.',
  ),
  ...errorGroup(
    ['portal_unavailable', 'provider_failed', 'provider_rejected', 'provider_malformed', 'invalid_capture', 'page_missing', 'page_malformed', 'page_too_large'],
    'The last read of this source did not come back in a usable form, so it was not accepted.',
  ),
  ...errorGroup(
    ['unexpected_final_url', 'unexpected_redirect', 'unexpected_page', 'origin_mismatch', 'path_mismatch', 'path_not_allowed', 'page_label_mismatch', 'page_label_missing', 'invalid_target', 'invalid_source'],
    'The last read of this source landed on a page we did not expect, so it was not accepted.',
  ),
  ...errorGroup(
    ['cross_page_disagreement', 'cross_page_mismatch', 'settlement_mismatch', 'extraction_mismatch', 'extraction_missing', 'source_timestamp_mismatch'],
    'Two pages of this source disagreed with each other, so the last read was not accepted.',
  ),
  ...errorGroup(
    ['currency', 'unexpected_currency', 'negative_amount', 'non_integer_cents', 'invalid_amount', 'overpaid', 'financial_input_missing', 'missing_required_amount', 'missing_settlement_amount', 'unexpected_settlement_amount', 'receipt_missing', 'receipt_without_amount', 'duplicate_receipt', 'unexpected_receipt'],
    'An amount in the last read of this source looked wrong or was missing, so it was not accepted.',
  ),
  ...errorGroup(
    ['field_missing', 'field_type', 'vocabulary', 'unexpected_vocabulary', 'bad_date', 'bad_pickup', 'bad_reference', 'missing_identifier', 'critical_identifier_absent', 'duplicate_reference', 'source_timestamp_missing', 'clock_uncertain'],
    'Some details in the last read of this source were missing or in an unexpected form, so it was not accepted.',
  ),
  cache_hit: 'The last read returned an older saved copy instead of the live source, so it was not accepted.',
  cache_state_unknown: 'The last read returned an older saved copy instead of the live source, so it was not accepted.',
};
function errorGroup(codes: string[], text: string): Record<string, string> {
  return Object.fromEntries(codes.map((c) => [c, text]));
}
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

// ---- orders, order detail, events (plain-language pass) ----

const BOOKING_TEXT: Record<string, string> = {
  confirmed: 'Booking confirmed',
  completed: 'Booking completed',
  cancelled: 'Booking cancelled',
};
/** The booking status as a short phrase. Unknown values are humanised, never hidden. */
export function bookingStatusText(s: string | null | undefined): string {
  if (!s) return 'Booking status unknown';
  return BOOKING_TEXT[s] ?? `Booking ${s.replace(/_/g, ' ').toLowerCase()}`;
}

/** What the settlement state means, in one sentence. `expected` is the platform's expected payout date, if known. */
export function settlementPlain(due: string | null | undefined, expected?: string | null): string {
  switch (due) {
    case 'settled':
      return 'The platform has paid out.';
    case 'pending_not_due':
      return expected ? `Not paid out yet. Expected ${formatDay(expected)}.` : 'Not paid out yet, and not due yet.';
    case 'pending_overdue':
      return expected ? `Not paid out, and ${formatDay(expected)} has passed.` : 'Not paid out, and the expected date has passed.';
    case 'pending_due_unknown':
      return 'Not paid out yet. No expected date is known.';
    default:
      return 'We do not know whether the platform has paid out.';
  }
}

/** A written state to sit beside a margin amount. */
export function marginStateText(kind: string | null | undefined, cents: number | null | undefined): string {
  if (kind === 'realized') return 'Settled: the platform has paid out and the supplier cost is confirmed by invoice.';
  if (kind === 'projected') return 'Order total less platform fee less agreed supplier cost. A different supplier invoice or payout fee would show up as a separate difference.';
  if (cents === null || cents === undefined) return 'Cannot be worked out yet because some figures are missing.';
  return 'Not available yet.';
}

const COMMISSION_TEXT: Record<string, string> = {
  ESTIMATED: 'Estimated',
  HELD: 'On hold',
  REVIEW: 'Needs review',
};
/** Commission state in words. */
export function commissionStateText(s: string | null | undefined): string {
  if (!s) return 'Unknown';
  return COMMISSION_TEXT[s] ?? humanize(s.toLowerCase());
}

const CLAIM_STATE_TEXT: Record<string, string> = {
  unconfirmed: 'Not confirmed',
  approved: 'Confirmed',
  superseded: 'Replaced by a later decision',
  booked: 'As booked',
};
export function claimStateText(s: string | null | undefined): string {
  if (!s) return 'Unknown';
  return CLAIM_STATE_TEXT[s] ?? humanize(s);
}

const ALLOCATION_STATE_TEXT: Record<string, string> = {
  approved: 'Approved',
  proposed: 'Proposed, not yet approved',
  pending: 'Waiting for a decision',
};
export function allocationStateText(s: string | null | undefined): string {
  if (!s) return 'Unknown';
  return ALLOCATION_STATE_TEXT[s] ?? humanize(s);
}

const CASE_LABELS: [RegExp, string][] = [
  [/^pickup/, 'Pickup time'],
  [/^invoice/, 'Supplier invoice'],
  [/^unit/, 'What a unit means'],
  [/^grouped/, 'Shared supplier bill'],
  [/^identity/, 'Which booking a line belongs to'],
  [/^(classify|duplicate)/, 'Possible duplicate rows'],
];
/** A review case named by what it is about, from its id. The id itself stays out of sight. */
export function caseLabel(id: string): string {
  return CASE_LABELS.find(([re]) => re.test(id))?.[1] ?? 'Review case';
}

const CASE_STATE_TEXT: Record<string, string> = {
  open: 'Needs your decision',
  unconfirmed: 'Needs your decision',
  resolved: 'Decided',
};
export function caseStateText(s: string | null | undefined): string {
  if (!s) return 'Unknown';
  return CASE_STATE_TEXT[s] ?? humanize(s);
}

/** Largest money first, unknown amounts last, open before decided. Stable: ties keep the server's order. */
export function sortByStake<T extends { amount_cents?: number | null; state?: string | null }>(items: T[]): T[] {
  const rank = (t: T) => (t.state === 'resolved' ? 1 : 0);
  const amt = (t: T) => (t.amount_cents === null || t.amount_cents === undefined ? -1 : Math.abs(t.amount_cents));
  return items
    .map((t, i) => ({ t, i }))
    .sort((a, b) => rank(a.t) - rank(b.t) || amt(b.t) - amt(a.t) || a.i - b.i)
    .map((x) => x.t);
}

// ---- queue / evidence plain-language pass ----

/** Which figures a problem source can affect. Names the measure, not the system. */
export function sourceImpact(sourceId: string | null | undefined, label?: string | null): string {
  const key = `${sourceId ?? ''} ${label ?? ''}`.toLowerCase();
  if (/portal/.test(key)) return 'Pickup times, booking amounts and payout dates from this portal may be missing or old.';
  if (/chat/.test(key)) return 'Pickup times and messages from this chat may be missing or old.';
  if (/procurement|supplier|invoice/.test(key)) return 'Supplier order and invoice amounts may be missing or old.';
  return 'Figures from this source may be missing or old.';
}

/** True when re-reading the booking portal (the Update data page) can retry this source. */
export function canRetryFromUpdatePage(sourceId: string | null | undefined, label?: string | null): boolean {
  return /portal/i.test(`${sourceId ?? ''} ${label ?? ''}`);
}

const TIER_HELP: Record<string, string> = {
  EXACT_ORDER_LEVEL: 'The source names this exact booking, so it clearly belongs to it.',
  SUPPORTED_PARTIAL: 'The source backs up part of the claim, but does not prove all of it.',
  AMBIGUOUS: 'The source could belong to more than one booking, so it has not been attached to any.',
  UNMATCHED: 'The source does not name a booking we know, so it has not been attached to one.',
};
/** One plain line for what an evidence tier means, or null when we have none. */
export function tierHelp(t: string | null | undefined): string | null {
  return (t && TIER_HELP[t]) || null;
}

/** Help for a case detail line that uses a term readers may not know. */
export function detailHelp(detail: string | null | undefined): string | null {
  if (detail && /shared lineage/i.test(detail)) {
    return 'Rows that come from the same original source count as one piece of evidence, not several, so they do not confirm each other.';
  }
  return null;
}

/** A time at the precision we have: date-only stays a date, otherwise local "12 Dec, 16:37". */
export function friendlyTimeAt(iso: string | null | undefined, precision?: string | null): string {
  if (!iso) return 'not yet';
  if (precision === 'date' || /^\d{4}-\d{2}-\d{2}$/.test(iso)) return formatDay(iso);
  return friendlyTime(iso);
}
