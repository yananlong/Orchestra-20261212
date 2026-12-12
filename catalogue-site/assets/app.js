// Tours site front end: plain JS, no build step. All tour, price and availability data comes from
// ONE static file (data/tours.json; data/tours.placeholder.json is the development fallback). The
// file is fetched on every page load, so a generator can rewrite it and the next visit sees it.
(function () {
  'use strict';
  const PAGE = 12;
  const FILE = 'data/catalogue.json';

  async function loadData() {
    try {
      const r = await fetch(FILE, { cache: 'no-store' });
      if (!r.ok) return null;
      const d = await r.json();
      return Array.isArray(d.tours) && d.tours.length ? { data: d, file: FILE } : null;
    } catch (e) { return null; }
  }
  const SYMBOL = { EUR: '€', GBP: '£', CNY: '¥', USD: '$' };
  const money = (t, v) => `${SYMBOL[t.currency] || `${t.currency} `}${Number(v).toFixed(2)}`;
  const eur = (t) => (t.price_amount == null ? 'Price on request' : `${money(t, t.price_amount)}${t.price_basis === 'per_group' ? ' per group' : ' per person'}`);
  const updated = (t) => t.scraped_at || t.updated_at || '';
  const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  const list = (a) => (Array.isArray(a) ? a : []);
  const hour = (t) => parseInt(String(t.time || '0').split(':')[0], 10);
  const timeOfDay = (h) => (h < 12 ? 'morning' : h < 17 ? 'afternoon' : 'evening');
  const norm = (s) => String(s || '').toLowerCase().replace(/[^a-z0-9]+/g, ' ').trim();
  const unique = (a) => [...new Set(a)].sort();

  function slotsFor(t, date) {
    return list(t.slots).filter((s) => !date || s.date === date);
  }
  function lowestPrice(t) { return t.price_amount == null ? Infinity : Number(t.price_amount); }

  // Similarity: exact = same normalised title; similar = same similarity_group.
  function similarTours(all, t) {
    return all.filter((o) => o !== t && (norm(o.title) === norm(t.title) || (t.similarity_group && o.similarity_group === t.similarity_group)))
      .map((o) => ({ o, label: norm(o.title) === norm(t.title) ? 'exact' : 'similar' }));
  }

  function fillSelect(id, values, allLabel) {
    const el = document.getElementById(id);
    if (!el) return;
    el.innerHTML = [allLabel, ...values].map((v) => `<option value="${esc(v)}">${esc(v)}</option>`).join('');
  }

  function card(t) {
    const next = list(t.slots).filter((s) => s.seats_left > 0)[0];
    return `<article class="card" data-id="${esc(t.tour_id)}">
      <div class="card__head"><span class="badge badge--${esc(t.site)}">${esc(t.site)}</span><span class="card__cat">${esc(t.category)}</span></div>
      <h3><a href="tour.html?id=${encodeURIComponent(t.tour_id)}">${esc(t.title)}</a></h3>
      <p class="muted">${esc(t.operator_or_seller)} · ${esc(t.duration_text)}</p>
      <p class="rating">★ ${esc(t.rating ?? '–')} <span class="muted">(${Number(t.review_count || 0).toLocaleString()} reviews)</span></p>
      <p class="price">${eur(t)}</p>
      <p class="slots">Times: ${list(t.slots).map((s) => `${esc(s.date.slice(5))} ${esc(s.time)}${s.seats_left > 0 ? '' : ' (sold out)'}`).join(' · ') || 'No slots listed'}</p>
      <p class="muted">Tour id ${esc(t.tour_id)} · updated ${esc(updated(t))}</p>
    </article>`;
  }

  async function listing() {
    const root = document.getElementById('app');
    if (!root) return;
    const loaded = await loadData();
    if (!loaded) { root.innerHTML = '<p class="error">Tour data is unavailable right now.</p>'; return; }
    const { data, file } = loaded;
    const tours = data.tours;
    document.getElementById('source').textContent = `${tours.length} tours · ${unique(tours.map((t) => t.operator_or_seller)).length} operators · catalogue last updated ${data.updated_at || 'unknown'}`;
    document.getElementById('weekend').textContent = data.weekend?.label || '';
    fillSelect('f-category', unique(tours.map((t) => t.category)), 'All categories');
    fillSelect('f-operator', unique(tours.map((t) => t.operator_or_seller)), 'All operators');
    fillSelect('f-site', unique(tours.map((t) => t.site)), 'Both sites');
    fillSelect('f-date', unique(tours.flatMap((t) => list(t.slots).map((s) => s.date))), 'Either day');
    const maxPrice = Math.max(100, ...tours.map((t) => Number(t.price_amount || 0)));
    const price = document.getElementById('f-price');
    price.max = String(Math.ceil(maxPrice));
    document.getElementById('f-price-out').textContent = `≤ €${Math.ceil(maxPrice)}`;
    let page = 0;

    function filtered() {
      const q = norm(document.getElementById('f-q').value);
      const cat = document.getElementById('f-category').value, op = document.getElementById('f-operator').value;
      const site = document.getElementById('f-site').value, date = document.getElementById('f-date').value;
      const tod = document.getElementById('f-time').value, max = Number(price.value);
      const out = tours.filter((t) => {
        const slots = slotsFor(t, date).filter((s) => s.seats_left > 0 || !date);
        return (!cat || t.category === cat) && (!op || t.operator_or_seller === op) && (!site || t.site === site)
          && (!date || slots.some((s) => s.seats_left > 0)) && (!tod || slots.some((s) => timeOfDay(hour(s)) === tod))
          && lowestPrice(t) <= max && (!q || norm(`${t.title} ${t.operator_or_seller} ${t.category} ${t.meeting_or_pickup_text} ${list(t.highlights).join(' ')}`).includes(q));
      });
      const sort = document.getElementById('f-sort').value;
      const key = { popular: (t) => -Number(t.review_count || 0), 'price-asc': lowestPrice, 'price-desc': (t) => -lowestPrice(t), rating: (t) => -Number(t.rating || 0), duration: (t) => Number(t.duration_hours || 0) }[sort];
      return out.sort((a, b) => key(a) - key(b) || a.tour_id.localeCompare(b.tour_id));
    }
    function render() {
      const rows = filtered();
      const pages = Math.max(1, Math.ceil(rows.length / PAGE));
      page = Math.min(page, pages - 1);
      const slice = rows.slice(page * PAGE, page * PAGE + PAGE);
      document.getElementById('count').textContent = `${rows.length} tour${rows.length === 1 ? '' : 's'} found`;
      document.getElementById('cards').innerHTML = slice.map(card).join('');
      document.getElementById('pager').innerHTML = pages > 1
        ? `<button class="btn" data-page="${page - 1}" ${page === 0 ? 'disabled' : ''}>Previous</button>
           <span>Page ${page + 1} of ${pages}</span>
           <button class="btn" data-page="${page + 1}" ${page === pages - 1 ? 'disabled' : ''}>Next</button>` : '';
      document.querySelectorAll('#pager [data-page]').forEach((b) => b.addEventListener('click', () => { page = Number(b.dataset.page); render(); window.scrollTo(0, 0); }));
    }
    ['f-q', 'f-category', 'f-operator', 'f-site', 'f-date', 'f-time', 'f-sort'].forEach((id) => document.getElementById(id).addEventListener('input', () => { page = 0; render(); }));
    price.addEventListener('input', () => { document.getElementById('f-price-out').textContent = `≤ €${price.value}`; page = 0; render(); });
    render();
  }

  async function detail() {
    const root = document.getElementById('app');
    if (!root) return;
    const id = new URLSearchParams(location.search).get('id');
    const loaded = await loadData();
    if (!loaded) { root.innerHTML = '<p class="error">Tour data is unavailable right now.</p>'; return; }
    const { data, file } = loaded;
    const t = data.tours.find((x) => x.tour_id === id);
    if (!t) { root.innerHTML = '<p class="error">No such tour.</p>'; return; }
    document.title = `${t.title} · London tours`;
    document.getElementById('source').textContent = `catalogue last updated ${data.updated_at || 'unknown'}`;
    const rows = (a) => list(a).map((x) => `<li>${esc(x)}</li>`).join('');
    const slots = list(t.slots).map((s) => `<tr><td>${esc(s.date)}</td><td>${esc(s.time)}</td><td class="${s.seats_left > 0 ? 'ok' : 'sold'}">${s.seats_left > 0 ? `${s.seats_left} seats left` : 'Sold out'}</td></tr>`).join('');
    const others = similarTours(data.tours, t);
    const mine = lowestPrice(t);
    const compare = others.map(({ o, label }) => {
      const p = lowestPrice(o);
      const diff = Number.isFinite(p) && Number.isFinite(mine) ? (p - mine) : null;
      const onlyThere = list(o.inclusions).filter((i) => !list(t.inclusions).includes(i));
      const onlyHere = list(t.inclusions).filter((i) => !list(o.inclusions).includes(i));
      return `<tr>
        <td><span class="badge badge--${esc(o.site)}">${esc(o.site)}</span> <span class="badge badge--${label}">${label}</span><br><a href="tour.html?id=${encodeURIComponent(o.tour_id)}">${esc(o.title)}</a><br><span class="muted">${esc(o.operator_or_seller)}</span></td>
        <td>${eur(o)}<br><span class="${diff > 0 ? 'worse' : diff < 0 ? 'better' : ''}">${diff == null || o.currency !== t.currency ? '' : diff === 0 ? 'same price' : `${diff > 0 ? '+' : '−'}${money(t, Math.abs(diff))}`}</span></td>
        <td>${esc(o.duration_text)}</td>
        <td>${esc(o.meeting_or_pickup_text)}</td>
        <td>${onlyThere.length ? `Includes: ${esc(onlyThere.join(', '))}` : ''}${onlyHere.length ? `${onlyThere.length ? '<br>' : ''}Lacks: ${esc(onlyHere.join(', '))}` : '<span class="muted">Same inclusions</span>'}</td>
      </tr>`;
    }).join('');
    root.innerHTML = `
      <nav class="crumbs"><a href="index.html">← All London tours</a> <span class="badge badge--${esc(t.site)}">${esc(t.site)}</span></nav>
      <article class="detail">
        <h1>${esc(t.title)}</h1>
        <p class="muted">${esc(t.operator_or_seller)} · ${esc(t.category)} · ★ ${esc(t.rating ?? '–')} (${Number(t.review_count || 0).toLocaleString()} reviews)</p>
        <p class="price price--big">${eur(t)} <span class="muted">${esc(t.price_text || '')}</span></p>
        <p class="muted">Tour id ${esc(t.tour_id)} · source page ${esc(t.url)} · last updated ${esc(updated(t))}</p>
        <p>${esc(t.description)}</p>
        <section><h2>Itinerary</h2><ol>${list(t.itinerary).map((x) => `<li>${esc(x)}</li>`).join('') || '<li class="muted">See description</li>'}</ol></section>
        <section class="grid2">
          <div><h2>What's included</h2><ul>${rows(t.inclusions) || '<li class="muted">Not stated</li>'}</ul></div>
          <div><h2>Not included</h2><ul>${rows(t.exclusions) || '<li class="muted">Not stated</li>'}</ul></div>
        </section>
        <section class="grid2">
          <div><h2>Meeting point</h2><p>${esc(t.meeting_or_pickup_text)}</p><h2>Duration & group size</h2><p>${esc(t.duration_text)}${t.group_size_max ? ` · max ${esc(t.group_size_max)} per group` : ''}</p></div>
          <div><h2>Cancellation policy</h2><p>${esc(t.cancellation_text)}</p><h2>Highlights</h2><ul>${rows(t.highlights)}</ul></div>
        </section>
        <section><h2>Availability this weekend (${esc(data.weekend?.label || '')}, ${esc(data.weekend?.timezone || 'local time')})</h2>
          <table><thead><tr><th>Date</th><th>Start</th><th>Seats</th></tr></thead><tbody>${slots || '<tr><td colspan="3" class="muted">No time slots listed</td></tr>'}</tbody></table></section>
        <section><h2>Similar tours from other operators</h2>
          <p class="muted">Near-identical offers side by side. Prices are as listed; nothing here reprices anything automatically.</p>
          ${others.length ? `<table><thead><tr><th>Offer</th><th>Price</th><th>Duration</th><th>Meeting / pickup</th><th>Inclusion differences</th></tr></thead><tbody>${compare}</tbody></table>` : '<p class="muted">No similar offer is listed for this tour.</p>'}</section>
      </article>`;
  }

  if (document.getElementById('cards')) listing(); else detail();
})();
