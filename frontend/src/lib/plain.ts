import type { BatchKind } from '../api/types';
import { formatDay, friendlyTime, humanize } from './format';

// Plain-language helpers for the Update data, Company memory and Compare pages.

/** "Brought in" counts as a sentence fragment: { orders: 5, chats: 3 } -> "5 orders, 3 chats". */
export function importedText(imported: Record<string, number> | null | undefined): string {
  const parts = Object.entries(imported ?? {}).map(([k, v]) => `${v} ${humanize(k).toLowerCase()}`);
  return parts.length ? parts.join(', ') : 'nothing new';
}

/** "1 new case needs your review" / "No new cases need review." */
export function newCasesText(n: number): string {
  if (n === 0) return 'No new cases need review.';
  return n === 1 ? '1 new case needs your review.' : `${n} new cases need your review.`;
}

const SCOPE_LABEL: Record<string, string> = {
  supplier: 'Supplier',
  product: 'Product',
  effective_from: 'Bookings created from',
};
/** A rule's scope as words: "Supplier S1, product shuttle, bookings created from 5 Dec 2026". */
export function scopeText(scope: Record<string, string> | null | undefined): string {
  const parts = Object.entries(scope ?? {}).map(([k, v]) => {
    const label = SCOPE_LABEL[k] ?? humanize(k);
    return `${label} ${k === 'effective_from' ? formatDay(v) : v}`;
  });
  return parts.length ? parts.join(', ') : 'Not limited';
}

/** What a rule means, by its kind. Unknown kinds are humanised, never hidden. */
export function ruleMeaning(kind: string): string {
  if (kind === 'source_unit_meaning') return 'On this supplier’s invoices, “unit” means one vehicle, not one traveler';
  if (kind === 'product_offer_mapping') return 'Links a supplier’s product name to our own product';
  return humanize(kind);
}

/** "3 documents" for a list of evidence ids; the ids themselves belong behind technical details. */
export function evidenceCountText(ids: string[] | null | undefined): string {
  const n = ids?.length ?? 0;
  if (n === 0) return 'No evidence attached';
  return n === 1 ? '1 piece of evidence' : `${n} pieces of evidence`;
}

// ---- remembered versions (so people never have to copy a long ID) ----

export interface KnownVersion { id: string; label: string; at: string; }
const KEY = 'pecunia.known-versions';

const BATCH_LABEL: Record<BatchKind, string> = {
  baseline: 'starting orders loaded',
  late_invoice: 'late supplier invoice added',
  grouped_invoice: 'shared supplier invoice added',
  supplier_clarification: 'supplier reply added',
  refresh: 'portal re-read',
  competitor_catalogue: 'competitor catalogue read',
};
export const batchLabel = (k: BatchKind): string => BATCH_LABEL[k];

/** Versions created from this browser, oldest first. Storage problems just mean an empty list. */
export function knownVersions(): KnownVersion[] {
  try {
    const raw = JSON.parse(localStorage.getItem(KEY) ?? '[]');
    return Array.isArray(raw) ? raw.filter((v) => v && typeof v.id === 'string') : [];
  } catch {
    return [];
  }
}

export function rememberVersion(v: KnownVersion): void {
  try {
    const rest = knownVersions().filter((x) => x.id !== v.id);
    localStorage.setItem(KEY, JSON.stringify([...rest, v].slice(-20)));
  } catch { /* remembering is a convenience only */ }
}

/** "12 Dec, 16:37 · late supplier invoice added" */
export function versionLabel(v: KnownVersion): string {
  return `${friendlyTime(v.at)} · ${v.label}`;
}

// ---- compare summary ----

/** One plain sentence about which figures moved. Unknown changes are named, never counted as zero. */
export function changeSummary(rows: { measure: string; change: string }[]): string {
  const moved = rows.filter((r) => r.change !== 'Unknown' && r.change !== '€0.00');
  const unknown = rows.filter((r) => r.change === 'Unknown');
  const parts: string[] = [];
  if (moved.length) parts.push(`Changed: ${moved.map((r) => `${r.measure.toLowerCase()} ${r.change}`).join('; ')}.`);
  else parts.push('None of the figures we can compare changed.');
  if (unknown.length) parts.push(`Could not compare: ${unknown.map((r) => r.measure.toLowerCase()).join(', ')} (not known in one or both versions).`);
  return parts.join(' ');
}
