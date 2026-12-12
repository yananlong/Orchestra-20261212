// Turns a claim's raw origin (who asserted it, where it was found, what kind of evidence backs it)
// into one of a few plain source kinds, so a viewer can see "this came from the platform record,
// that came from a WhatsApp line" without reading identifiers.
import type { Claim, Evidence, TourClaim, TourField } from '../api/types';
import { claimWhen, humanize } from './format';

export type SourceKind = 'platform' | 'reseller' | 'whatsapp' | 'call' | 'supplier' | 'other';

export const KIND_LABEL: Record<SourceKind, string> = {
  platform: 'Platform API record',
  reseller: 'Reseller page',
  whatsapp: 'WhatsApp line',
  call: 'Call transcript',
  supplier: 'Supplier message',
  other: 'Other source',
};
/** A short text mark so the kind is never carried by colour alone. */
export const KIND_MARK: Record<SourceKind, string> = {
  platform: 'API', reseller: 'WEB', whatsapp: 'CHAT', call: 'CALL', supplier: 'MSG', other: 'SRC',
};

export interface Origin {
  asserted_by?: string | null;
  locator?: string | null;
  source_label?: string | null;
  source_type?: string | null;
}

export function sourceKind(o: Origin): SourceKind {
  const by = (o.asserted_by ?? '').toLowerCase();
  const loc = (o.locator ?? '').toLowerCase();
  const label = (o.source_label ?? '').toLowerCase();
  const type = (o.source_type ?? '').toLowerCase();
  const text = `${loc} ${label}`;
  if (by === 'reseller' || loc.startsWith('/reseller') || type.includes('reseller')) return 'reseller';
  if (by === 'portal' || loc.startsWith('/merchant') || type.includes('portal') || /merchant portal|platform/.test(label) || type.includes('platform_api')) return 'platform';
  if (by.startsWith('spk-') || type.includes('transcript') || type.includes('call') || /call|transcript/.test(text)) return 'call';
  if (type.includes('whatsapp') || /whatsapp|\bwa-/.test(text) || /:line \d+/.test(text)) return 'whatsapp';
  if (type.includes('supplier') || label.startsWith('supplier') || type.includes('chat')) return 'supplier';
  return 'other';
}

/** One claim, ready to draw: where it came from and what it said. */
export interface TraceClaim {
  id: string;
  kind: SourceKind;
  /** Plain name of the source kind, e.g. "WhatsApp line". */
  sourceName: string;
  /** Where in that source, e.g. "line 4" or "/reseller/bookings". */
  where: string | null;
  who: string | null;
  valueText: string;
  state?: string | null;
  evidenceIds: string[];
}
export interface TraceField {
  field: string;
  title: string;
  state: string | null;
  claims: TraceClaim[];
}

const FIELD_TITLE: Record<string, string> = {
  pickup: 'Pickup time',
  pickup_location: 'Pickup place',
  party_size: 'Party size',
  product: 'Tour',
  unit: 'Unit meaning',
};
export const fieldTitle = (f: string): string => FIELD_TITLE[f] ?? humanize(f);

/** A value of any shape as a short phrase. Objects with date/time read as a pickup time. */
export function valueText(v: unknown): string {
  if (v === null || v === undefined || v === '') return 'No value';
  if (typeof v === 'object') {
    const o = v as { date?: string | null; time?: string | null; timezone?: string | null };
    if (o.time || o.date) return o.time && o.date ? claimWhen({ date: o.date, time: o.time, timezone: o.timezone }) : (o.time ?? o.date ?? 'No value');
    return JSON.stringify(v);
  }
  return String(v);
}

/** "wa-export-tideline-2026-12:line 4" becomes "line 4". Paths are kept as they are. */
export function shortWhere(locator: string | null | undefined): string | null {
  if (!locator) return null;
  const m = /(line \d+)$/i.exec(locator);
  return m ? m[1] : locator;
}

function evidenceType(ids: string[], evidence: Evidence[] | undefined): string | null {
  for (const id of ids) {
    const e = evidence?.find((x) => x.evidence_id === id);
    if (e) return e.source_type;
  }
  return null;
}

export function traceFromClaim(c: Claim, evidence?: Evidence[]): TraceClaim {
  const type = evidenceType(c.evidence_ids, evidence);
  const ev = evidence?.find((e) => c.evidence_ids.includes(e.evidence_id));
  const kind = sourceKind({ asserted_by: c.asserted_by, locator: c.locator ?? ev?.locator, source_label: c.source_label, source_type: type });
  return {
    id: c.claim_id,
    kind,
    sourceName: KIND_LABEL[kind],
    where: shortWhere(c.locator ?? ev?.locator ?? (kind === 'other' ? c.source_label : null)),
    who: c.asserted_by ?? null,
    valueText: c.date || c.time ? claimWhen(c) : valueText(c.value),
    state: c.state,
    evidenceIds: c.evidence_ids,
  };
}

/** Claims of an order or case, grouped by field. */
export function traceFieldsFromClaims(claims: Claim[], evidence?: Evidence[], only?: string): TraceField[] {
  const by = new Map<string, Claim[]>();
  for (const c of claims) {
    if (only && c.field !== only) continue;
    by.set(c.field, [...(by.get(c.field) ?? []), c]);
  }
  return [...by.entries()].map(([field, cs]) => {
    const states = new Set(cs.map((c) => c.state));
    const approved = states.has('approved');
    const distinct = new Set(cs.map((c) => `${c.value ?? ''}|${c.date ?? ''}|${c.time ?? ''}`)).size;
    return {
      field,
      title: fieldTitle(field),
      state: approved ? 'confirmed' : distinct > 1 ? 'conflicted' : 'unconfirmed',
      claims: cs.map((c) => traceFromClaim(c, evidence)),
    };
  });
}

export function traceFromTourClaim(c: TourClaim): TraceClaim {
  const kind = sourceKind({ asserted_by: c.asserted_by, locator: c.locator });
  return {
    id: c.claim_id,
    kind,
    sourceName: KIND_LABEL[kind],
    where: shortWhere(c.locator),
    who: kind === 'reseller' ? null : c.asserted_by,
    valueText: valueText(c.value),
    evidenceIds: c.evidence_ids,
  };
}
export function traceFromTourField(f: TourField): TraceField {
  return { field: f.field, title: fieldTitle(f.field), state: f.state, claims: f.claims.map(traceFromTourClaim) };
}

export function fieldStateText(s: string | null | undefined): string {
  switch (s) {
    case 'confirmed': return 'Confirmed';
    case 'conflicted': return 'Conflicted';
    case 'unconfirmed': return 'Not confirmed';
    default: return humanize(s);
  }
}
export const fieldStateTone = (s: string | null | undefined): 'ok' | 'pending' | 'error' | 'neutral' =>
  s === 'confirmed' ? 'ok' : s === 'conflicted' ? 'error' : s === 'unconfirmed' ? 'pending' : 'neutral';
