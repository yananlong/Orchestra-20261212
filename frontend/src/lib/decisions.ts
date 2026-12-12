import type { Classification, ClassificationItem, ReviewCaseSummary } from '../api/types';
import { caseLabel, claimWhen, formatMoney, humanize, sortByStake } from './format';
import { fieldTitle, valueText } from './provenance';

// ---------------------------------------------------------------- unit meaning
export type UnitMeaning = 'vehicle' | 'traveler' | 'unsure';

export const UNIT_QUESTION = "What does one unit on this supplier's invoice mean?";

export const UNIT_OPTIONS: { value: UnitMeaning; label: string }[] = [
  { value: 'vehicle', label: 'One unit is one vehicle' },
  { value: 'traveler', label: 'One unit is one traveler' },
  { value: 'unsure', label: "I'm not sure yet — don't decide" },
];

/**
 * The unit-meaning API takes no structured meaning, only a free-text rationale. The chosen
 * meaning is therefore written into the rationale, followed by the reader's optional note.
 */
export function unitRationale(meaning: 'vehicle' | 'traveler', note: string): string {
  const base = `One unit on this supplier's invoice means one ${meaning}.`;
  return note.trim() ? `${base} ${note.trim()}` : base;
}

const SOURCE_NAME: Record<string, string> = {
  procurement: 'Supplier document',
  supplier_response: 'Supplier reply',
  whatsapp: 'WhatsApp message',
  merchant_portal: 'Merchant portal',
  platform_chat: 'Platform chat',
};
/** A source type in words a non-specialist uses. */
export function sourceName(type: string | null | undefined): string {
  if (!type) return 'Unknown source';
  return SOURCE_NAME[type] ?? humanize(type);
}

// ---------------------------------------------------------------- duplicate / bundle rows
export type RowChoice = 'count' | 'addon' | 'repeat';

export const ROW_CHOICES: { value: RowChoice; label: string }[] = [
  { value: 'count', label: 'Count it' },
  { value: 'addon', label: 'Add-on that belongs with another row' },
  { value: 'repeat', label: "Same as another row — don't count twice" },
];

export function choiceOfClass(c: Classification | '' | null | undefined): RowChoice | '' {
  if (c === 'single' || c === 'bundle_core') return 'count';
  if (c === 'bundle_addon') return 'addon';
  if (c === 'double_entry') return 'repeat';
  return '';
}

/**
 * Plain choices back to the API's four classes. "Count it" keeps a previously set class when there
 * was one; otherwise it is `bundle_core` when an add-on on the same booking belongs with it and
 * `single` when it stands alone. Both count the same way, so only the stored label differs.
 */
export function classesFromChoices(
  items: ClassificationItem[],
  choices: Record<string, RowChoice | ''>,
  initial: Record<string, Classification | ''> = {},
): Record<string, Classification> {
  const out: Record<string, Classification> = {};
  for (const i of items) {
    const c = choices[i.id];
    if (!c) continue;
    if (c === 'repeat') out[i.id] = 'double_entry';
    else if (c === 'addon') out[i.id] = 'bundle_addon';
    else {
      const was = initial[i.id];
      if (was && choiceOfClass(was) === 'count') out[i.id] = was;
      else {
        const hasAddon = items.some((o) => o.id !== i.id && o.order_ref != null && o.order_ref === i.order_ref && choices[o.id] === 'addon');
        out[i.id] = hasAddon ? 'bundle_core' : 'single';
      }
    }
  }
  return out;
}

function plainService(s: string | null | undefined): string {
  if (!s) return 'Service not named';
  const t = s.replace(/[-_]+/g, ' ').trim().toLowerCase();
  return t.charAt(0).toUpperCase() + t.slice(1);
}

/** One sentence for a row, numbered by position so two rows with the same service stay apart. */
export function rowTitle(items: ClassificationItem[], item: ClassificationItem): string {
  const n = items.findIndex((x) => x.id === item.id) + 1;
  const where = item.order_ref ? `booking ${item.order_ref}` : 'a booking that is not known';
  return `Row ${n}: ${plainService(item.service_label)} on ${where}`;
}

/** Why a row might be a repeat, from the source lineage, without showing lineage codes. */
export function rowHint(items: ClassificationItem[], item: ClassificationItem): string | null {
  const num = (x: ClassificationItem) => items.findIndex((y) => y.id === x.id) + 1;
  const from = items.find((o) => o.id !== item.id && item.lineage && item.lineage.includes(o.id));
  if (from) return `It comes from the same source line as row ${num(from)}, so it may be a repeat of it.`;
  const into = items.filter((o) => o.id !== item.id && o.lineage && o.lineage.includes(item.id));
  if (into.length) return `${into.map((o) => `Row ${num(o)}`).join(' and ')} come${into.length === 1 ? 's' : ''} from this row's source line, so ${into.length === 1 ? 'it' : 'they'} may repeat this one.`;
  return null;
}

type WithAmount = ClassificationItem & { amount_cents?: number | null };
function sumKnown(rows: ClassificationItem[]): number | null {
  if (!rows.length) return null;
  let sum = 0;
  for (const r of rows) {
    const c = (r as WithAmount).amount_cents;
    if (c === null || c === undefined) return null;
    sum += c;
  }
  return sum;
}

export interface ClassifyEffect {
  counted: ClassificationItem[];
  excluded: ClassificationItem[];
  countedCents: number | null;
  excludedCents: number | null;
}
/** Which rows count and which do not. Totals are shown only when every row in the group has an amount. */
export function classifyEffect(items: ClassificationItem[], classes: Record<string, Classification>): ClassifyEffect {
  const counted = items.filter((i) => classes[i.id] && classes[i.id] !== 'double_entry');
  const excluded = items.filter((i) => classes[i.id] === 'double_entry');
  return { counted, excluded, countedCents: sumKnown(counted), excludedCents: sumKnown(excluded) };
}

const rows = (n: number) => `${n} ${n === 1 ? 'row' : 'rows'}`;
/** "Counted: 3 rows. Counted total: Unknown (…)" with the measure named beside the number. */
export function effectLine(label: 'Counted' | 'Not counted', group: ClassificationItem[], cents: number | null): string {
  const total = group.length === 0
    ? 'none'
    : cents === null ? 'Unknown (the source has not reported an amount for these rows yet)' : formatMoney(cents);
  return `${label}: ${rows(group.length)}. ${label === 'Counted' ? 'Total of counted rows' : 'Total of rows not counted'}: ${total}.`;
}

// ---------------------------------------------------------------- after saving
/** Open cases other than the one just decided, and the one with the most money first. */
export function otherOpenCases(cases: ReviewCaseSummary[], currentId?: string | null) {
  const open = cases.filter((c) => c.state !== 'resolved' && c.id !== currentId);
  const next = sortByStake(open)[0] ?? null;
  return { count: open.length, next, nextLabel: next ? (caseLabel(next.id) !== 'Review case' ? caseLabel(next.id) : next.title) : null };
}

export function remainingText(count: number): string {
  if (count === 0) return 'No other cases need your decision.';
  return count === 1 ? '1 other case still needs your decision.' : `${count} other cases still need your decision.`;
}

// ---------------------------------------------------------------- decisions-2: summaries, allocation wording
/** "14:05" from a Date, in the reader's local time. */
export function clockTime(d: Date): string {
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
}

/** An order id such as "harbor-4473" as the booking number a reader knows: "4473". */
export function orderNumber(id: string | null | undefined): string {
  if (!id) return 'not known';
  return id.replace(/^.*-/, '');
}

/** A candidate label such as "PO3 / 4473" reduced to its booking number when it has one. */
export function candidateOrder(c: { id: string; label?: string } | undefined, fallbackId: string): string {
  const fromLabel = c?.label?.includes('/') ? c.label.split('/').pop()?.trim() : '';
  return fromLabel || orderNumber(c?.id ?? fallbackId);
}

/** "€350.00 now counts as supplier cost on order 4473" */
export function costLine(cents: number | null | undefined, order: string): string {
  return `${formatMoney(cents)} now counts as supplier cost on order ${order}`;
}

export const COMMON_ZONES: { value: string; label: string }[] = [
  { value: 'Europe/Paris', label: 'Paris (Europe/Paris)' },
  { value: 'Europe/London', label: 'London (Europe/London)' },
  { value: 'Europe/Berlin', label: 'Berlin (Europe/Berlin)' },
  { value: 'Europe/Madrid', label: 'Madrid (Europe/Madrid)' },
  { value: 'Europe/Rome', label: 'Rome (Europe/Rome)' },
  { value: 'Europe/Lisbon', label: 'Lisbon (Europe/Lisbon)' },
  { value: 'America/New_York', label: 'New York (America/New_York)' },
  { value: 'UTC', label: 'Universal time (UTC)' },
];
/** The common zones, plus the current one when it is not among them, so no stored value is lost. */
export function zoneOptions(current: string): { value: string; label: string }[] {
  return !current || COMMON_ZONES.some((z) => z.value === current) ? COMMON_ZONES : [{ value: current, label: current }, ...COMMON_ZONES];
}

export interface AllocationStatus { text: string; tone: 'ok' | 'error' }
/**
 * One sentence about the split. The money difference comes first because it is what the reader can
 * act on; a missing order or a single line that differs from the invoice is named only when the
 * totals already agree.
 */
export function allocationStatus(
  bill: { lines: { line_id: string; total_cents: number | null }[]; document_total_cents: number },
  inputs: Record<string, { order: string; amount: string }>,
  check: { sumCents: number; remainingCents: number; ok: boolean },
  parse: (s: string) => number | null,
): AllocationStatus {
  const bad = bill.lines.find((l) => parse(inputs[l.line_id]?.amount ?? '') === null);
  if (bad) return { text: `Enter the amount for ${bad.line_id} as a number, for example 350.00.`, tone: 'error' };
  if (check.remainingCents < 0) return { text: `${formatMoney(-check.remainingCents)} too much`, tone: 'error' };
  if (check.remainingCents > 0) return { text: `${formatMoney(check.remainingCents)} still to share out`, tone: 'error' };
  const noOrder = bill.lines.find((l) => !inputs[l.line_id]?.order);
  if (noOrder) return { text: `Choose the order that ${noOrder.line_id} belongs to.`, tone: 'error' };
  const off = bill.lines.find((l) => {
    const c = parse(inputs[l.line_id]?.amount ?? '');
    return l.total_cents !== null && c !== null && c !== l.total_cents;
  });
  if (off) return { text: `${off.line_id} is ${formatMoney(parse(inputs[off.line_id].amount))} here but ${formatMoney(off.total_cents)} on the invoice.`, tone: 'error' };
  return { text: 'Adds up to the document total', tone: 'ok' };
}

/** Grouped-bill totals, each named; an unknown total says so instead of showing a number. */
export function billSummary(b: { document_total_cents: number; linked_cents: number | null; unlinked_cents: number | null; pending_cents: number | null }): string {
  const part = (label: string, c: number | null) => `${label} ${c === null || c === undefined ? 'not known yet' : formatMoney(c)}`;
  return [
    `Document total ${formatMoney(b.document_total_cents)}`,
    part('matched to an order:', b.linked_cents),
    part('not matched to an order:', b.unlinked_cents),
    part('pending approval', b.pending_cents),
  ].join(' · ');
}

const eurValue = (v: string | null | undefined): number | null => {
  if (!v) return null;
  const t = v.replace(/^\s*(EUR|€)\s*/i, '').replace(/,/g, '').trim();
  return /^\d+(\.\d{1,2})?$/.test(t) ? Math.round(Number(t) * 100) : null;
};
/** The direction of an invoice difference, from the two claims when both carry an amount. */
export function invoiceDifference(
  amountCents: number | null | undefined,
  claims: { field: string; value: string | null }[],
): string | null {
  const inv = eurValue(claims.find((c) => c.field === 'invoice_total')?.value);
  const agreed = eurValue(claims.find((c) => c.field === 'agreed_cost')?.value);
  if (inv !== null && agreed !== null) {
    if (inv === agreed) return 'The supplier invoice matches the agreed cost.';
    return `The supplier invoice is ${formatMoney(Math.abs(inv - agreed))} ${inv > agreed ? 'higher' : 'lower'} than the agreed cost.`;
  }
  if (amountCents === null || amountCents === undefined) return null;
  return `The supplier invoice and the agreed cost differ by ${formatMoney(Math.abs(amountCents))}. Which one is higher is not stated.`;
}

type SummaryDecision = {
  kind: string; approved_value?: { date?: string | null; time?: string | null; timezone?: string | null } | null;
  confirmations?: Record<string, unknown>;
  rationale?: string; line_id?: string | null; resolved_order_id?: string | null;
  allocations?: { line_id: string; order_id: string; amount_cents: number }[];
};
/** What was decided, in a sentence a non-specialist can read. */
export function decisionSummary(d: SummaryDecision, items?: ClassificationItem[] | null): string {
  switch (d.kind) {
    case 'pickup_resolution':
      return d.approved_value ? `Pickup confirmed as ${claimWhen(d.approved_value)}.` : 'The pickup time was confirmed.';
    case 'tour_confirmation_resolution': {
      const lines = Object.entries(d.confirmations ?? {}).map(([field, v]) => `${fieldTitle(field)} confirmed as ${valueText(v)}.`);
      return lines.length ? lines.join(' ') : 'The booking details were confirmed.';
    }
    case 'unit_meaning_case': {
      const m = /means one (vehicle|traveler)/i.exec(d.rationale ?? '');
      return m ? `One unit on the supplier's invoice means one ${m[1].toLowerCase()}.` : "What one unit means on the supplier's invoice was decided for this case.";
    }
    case 'identity_mapping':
      return d.resolved_order_id ? `Invoice line${d.line_id ? ` ${d.line_id}` : ''} belongs to order ${orderNumber(d.resolved_order_id)}.` : 'An invoice line was matched to a booking.';
    case 'grouped_bill_allocation':
      return d.allocations?.length
        ? `${d.allocations.map((a) => `${formatMoney(a.amount_cents)} counts as supplier cost on order ${orderNumber(a.order_id)}`).join('; ')}.`
        : 'The invoice was split across orders.';
    case 'duplicate_bundle_classification': {
      const decided = (items ?? []).filter((i) => i.approved_class);
      if (!decided.length) return 'Each row was reviewed. No row was deleted.';
      const out = decided.filter((i) => i.approved_class === 'double_entry').length;
      const inn = decided.length - out;
      return `${inn} ${inn === 1 ? 'row counts' : 'rows count'}; ${out} ${out === 1 ? 'row is' : 'rows are'} not counted because ${out === 1 ? 'it repeats' : 'they repeat'} another row. No row was deleted.`;
    }
    default:
      return 'A decision was recorded.';
  }
}
