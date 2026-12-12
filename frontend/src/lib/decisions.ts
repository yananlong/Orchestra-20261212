import type { Classification, ClassificationItem, ReviewCaseSummary } from '../api/types';
import { caseLabel, formatMoney, humanize, sortByStake } from './format';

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
