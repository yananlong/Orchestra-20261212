import { useEffect, useRef } from 'react';
import { useLocation } from 'react-router-dom';

const SUFFIX = 'Pecunia';

/** "Review queue — Pecunia". An empty heading falls back to the product name alone. */
export function titleFor(heading: string | null | undefined): string {
  const h = heading?.replace(/\s+/g, ' ').trim();
  return h ? `${h} — ${SUFFIX}` : SUFFIX;
}

/**
 * Keeps the browser tab title in step with the page heading and, after a move to another page,
 * puts focus on that heading so keyboard and screen-reader users start at the top of the new
 * content. The first load is left alone (the browser already starts at the top), as are changes
 * that only touch the query string, such as choosing a saved version.
 *
 * It follows the <h1> inside `#main`, so pages whose heading arrives with their data (a case title,
 * "Booking 4471") get the right title without each page repeating it.
 */
export function usePageTitle(): void {
  const { pathname } = useLocation();
  const firstPath = useRef<string | null>(null);

  useEffect(() => {
    const main = document.getElementById('main');
    if (!main) return;
    const moved = firstPath.current !== null && firstPath.current !== pathname;
    firstPath.current = pathname;
    let focused = !moved;
    const sync = () => {
      const h1 = main.querySelector('h1');
      document.title = titleFor(h1?.textContent);
      if (h1 && !focused) {
        focused = true;
        h1.setAttribute('tabindex', '-1');
        h1.focus({ preventScroll: false });
      }
    };
    sync();
    const observer = new MutationObserver(sync);
    observer.observe(main, { childList: true, subtree: true, characterData: true });
    return () => observer.disconnect();
  }, [pathname]);
}
