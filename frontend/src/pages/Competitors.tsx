import { api } from '../api/client';
import type { CompetitorComparison, CompetitorOfferView } from '../api/types';
import { LoadProblem } from '../components/Provenance';
import { ContextBar, Loading, Section, StatusPill } from '../components/ui';
import { useLoad, useSnapshotParam } from '../lib/hooks';
import { formatMoney, formatSigned, friendlyTime } from '../lib/format';

/** Plain words for a verdict; "withheld" means a cheaper price was seen but may not be called current. */
export function verdictText(r: CompetitorComparison): string {
  const diff = r.price_difference_cents;
  const cheaper = diff !== null && diff < 0;
  switch (r.verdict) {
    case 'exact_cheaper': return cheaper ? `Competitor undercuts us by ${moneyText(diff && -diff)}` : 'Same tour, competitor not cheaper';
    case 'comparable_cheaper': return cheaper ? `A similar tour undercuts us by ${moneyText(diff && -diff)}` : 'Similar tour, competitor not cheaper';
    case 'not_cheaper': return 'We are not undercut';
    case 'withheld': return `Lower price seen (${moneyText(diff, r.offer?.currency)}), not confirmed as current`;
    default: return 'Cannot be compared';
  }
}

export function verdictTone(r: CompetitorComparison): 'ok' | 'pending' | 'error' | 'neutral' {
  if (r.status !== 'actionable') return r.verdict === 'withheld' ? 'pending' : 'neutral';
  return r.verdict === 'exact_cheaper' || r.verdict === 'comparable_cheaper' ? 'error' : 'ok';
}

export function reasonText(reason: string): string {
  const bare: Record<string, string> = {
    currency_mismatch: 'The competitor offer is in another currency, so no difference is worked out.',
    basis_mismatch: 'The competitor offer is priced per group or per person on another basis than our booking, so no difference is worked out.',
    our_price_unknown: 'Our booking total is not known yet, so there is nothing to compare against.',
    no_matching_offer: 'No offer of this tour is in the catalogue.',
    fees_taxes_unknown: 'The competitor page does not say whether fees and taxes are included, so no difference is worked out.',
    skew_exceeded: 'The two prices were read too far apart in time to compare as current.',
    skew_unprovable: 'The times at which the two prices were read are not known well enough to compare them as current.',
  };
  if (bare[reason]) return bare[reason];
  const [side, code] = reason.split(':');
  const whose = side === 'offer' ? 'The competitor price ' : side === 'reference' ? 'Our booking price ' : '';
  const what: Record<string, string> = {
    source_update_stale: 'was last updated on its page too long ago to count as current.',
    too_old: 'was read too long ago to count as current.',
    acquisition_invalid: 'has a read time that does not make sense.',
    acquisition_in_future: 'has a read time later than now.',
    later_failure: 'is kept from an earlier read because the latest read of its page failed.',
    skew: 'and the competitor price were read too far apart to compare as current.',
    currency_mismatch: 'is in another currency, so no difference is worked out.',
    basis_mismatch: 'is priced on another basis (per person or per group), so no difference is worked out.',
    party_exceeds_capacity: 'is for a group smaller than this booking.',
    our_price_unknown: 'Our booking total is not known yet, so there is nothing to compare against.',
    no_matching_offer: 'No offer of this tour is in the catalogue.',
  };
  return `${whose}${what[code] ?? `cannot be used (${reason}).`}`;
}

const matchText = (r: CompetitorComparison) =>
  r.match?.kind === 'exact' ? 'Same tour title' : r.match?.kind === 'comparable' ? `Similar tour (${r.match.basis?.replace('similarity_group:', 'comparison group ') ?? 'reviewed match'})` : 'No match';

/** Money in the offer's own currency; never converted. */
export function moneyText(cents: number | null | undefined, currency?: string | null): string {
  if (cents === null || cents === undefined) return 'Not known';
  if (!currency || currency === 'EUR') return formatMoney(cents);
  return new Intl.NumberFormat('en-IE', { style: 'currency', currency }).format(cents / 100);
}

const priceText = (cents: number | null | undefined, currency: string | null | undefined) => `${moneyText(cents, currency)}`;

export function offerSiteUrl(o: CompetitorOfferView): string | null {
  try {
    const u = new URL(o.source_url);
    return u.protocol === 'http:' || u.protocol === 'https:' ? u.toString() : null;
  } catch {
    return null;
  }
}

export function CompetitorsPage() {
  const { snapshot } = useSnapshotParam();
  const { data, error, loading, reload } = useLoad(() => api.competitors(snapshot), [snapshot]);
  const rows = data?.comparisons ?? [];
  const undercuts = rows.filter((r) => r.status === 'actionable' && r.price_difference_cents !== null && r.price_difference_cents < 0).length;
  return (
    <>
      <h1>Competitor prices</h1>
      <p className="intro">
        Each tour booking is set against the public offers of other operators for the same or a similar tour, read from their catalogue
        pages. A lower competitor price is a signal to look, never a change to our prices. Prices are compared only when both sides
        were read recently enough to count as current; otherwise the price is shown with the reason it cannot be acted on.
      </p>
      <ContextBar env={data} />
      <LoadProblem error={error} onRetry={reload} what="The competitor price view" />
      {loading && !data ? <Loading what="competitor prices" /> : null}
      {data?.reason ? <p className="note note-pending" role="status">{data.reason === 'no_competitor_observations' ? 'No competitor catalogue has been read yet. Use Update data to read one.' : 'No tour booking has both a tour and a party size yet.'}</p> : null}
      {data && !data.reason ? (
        <>
          <p>
            {rows.length} bookings compared.{' '}
            {undercuts ? <><strong>{undercuts} {undercuts === 1 ? 'booking is' : 'bookings are'} undercut</strong>, shown first.</> : 'No booking is undercut by a current offer.'}
          </p>
          <p className="muted">
            Judged {friendlyTime(data.evaluated_at)} under comparison policy {data.policy_version}: both prices must have been read within {Math.round(data.policy.max_age_s / 60)} minutes and at most {Math.round(data.policy.max_skew_s / 60)} minutes apart.
          </p>
          <Section title="Bookings against competitor offers">
            {rows.length === 0 ? <p>Nothing to compare yet.</p> : (
              <div className="scroll" role="region" aria-label="Competitor comparisons" tabIndex={0}>
                <table className="tours competitors">
                  <caption className="visually-hidden">Our bookings with the matching competitor offer and the price difference</caption>
                  <thead>
                    <tr>
                      <th scope="col">Booking</th>
                      <th scope="col">Our price</th>
                      <th scope="col">Competitor offer</th>
                      <th scope="col">Competitor price</th>
                      <th scope="col">Difference</th>
                      <th scope="col">Result</th>
                    </tr>
                  </thead>
                  {rows.map((r) => {
                    const o = r.offer;
                    const href = o ? offerSiteUrl(o) : null;
                    return (
                      <tbody key={r.booking.booking_key} id={`comparison-${r.booking.booking_ref}`}>
                        <tr>
                          <th scope="row">{r.booking.booking_ref}<div className="muted">{r.booking.product.title ?? r.booking.product.product_id} · for {r.booking.party_size ?? '?'}</div></th>
                          <td>{r.price_difference_cents === null && r.our_price?.amount_cents !== null && o ? <span className="visually-hidden">Not compared: </span> : null}{priceText(r.our_price?.amount_cents, r.our_price?.currency)}<div className="muted">{r.match ? matchText(r) : 'No match'}</div></td>
                          <td>
                            {o ? (
                              <>
                                <div>{o.title}</div>
                                <div className="muted">{o.operator ?? 'Operator not shown'} · {o.duration_text ?? 'Duration not shown'}</div>
                                {href ? <a href={href} target="_blank" rel="noopener noreferrer">Open the offer's page</a> : null}
                              </>
                            ) : <span className="muted">No offer to show</span>}
                          </td>
                          <td>{o ? <>{priceText(o.all_in_cents, o.currency)}<div className="muted">{o.raw_price_text} · {o.priced_from === 'listing_price' ? 'listed price' : o.priced_from.replace('slot:', 'time slot ')} · fees and taxes {o.fees_taxes === 'included' ? 'included' : o.fees_taxes === 'excluded' ? 'not stated as included' : 'not stated'}</div></> : '—'}</td>
                          <td>{r.price_difference_cents === null ? <span className="muted">Not worked out</span> : <strong className={r.price_difference_cents < 0 ? 'undercut' : ''}>{r.price_difference_cents === 0 ? moneyText(0, o?.currency) : formatSigned(r.price_difference_cents)}{r.price_difference_cents < 0 ? ' (they are cheaper)' : ' (we are cheaper or equal)'}</strong>}</td>
                          <td><StatusPill text={verdictText(r)} tone={verdictTone(r)} /></td>
                        </tr>
                        {r.status !== 'actionable' || o ? (
                          <tr>
                            <td colSpan={6}>
                              <details className="tech" open={r.status !== 'actionable'}>
                                <summary>{r.status === 'actionable' ? 'About this comparison' : 'Why this cannot be acted on'}, {r.booking.booking_ref}</summary>
                                <div className="tech-body">
                                  {r.status !== 'actionable' ? (
                                    <ul>{r.reasons.map((reason) => <li key={reason}>{reasonText(reason)}</li>)}</ul>
                                  ) : null}
                                  {o ? (
                                    <ul>
                                      {o.inclusions ? <li>Included: {o.inclusions}</li> : <li>Inclusions are shown on the offer's own page.</li>}
                                      <li>Pickup: {o.pickup ?? 'not shown'}</li>
                                      <li>Cancellation: {o.cancellation ?? 'not shown'}</li>
                                      <li>Page last updated {friendlyTime(o.source_updated_at)}; read {friendlyTime(o.acquired_upper)} ({o.capture_mode === 'catalogue_listing' ? 'from a listing page' : 'from its own page'}{o.capture_id ? `, read ID ${o.capture_id}` : ''}).</li>
                                      <li>Source: <a href={href ?? '#'} target="_blank" rel="noopener noreferrer">{o.source_url}</a></li>
                                    </ul>
                                  ) : null}
                                </div>
                              </details>
                            </td>
                          </tr>
                        ) : null}
                      </tbody>
                    );
                  })}
                </table>
              </div>
            )}
          </Section>
        </>
      ) : null}
    </>
  );
}
