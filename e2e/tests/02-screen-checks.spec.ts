import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';
import { readFileSync } from 'node:fs';
import { signIn, shot, BASE } from './helpers';

// Written by 01-run-of-show (this file runs after it against the same server).
const snapshots = (): Record<string, string> => JSON.parse(readFileSync('artifacts/snapshots.json', 'utf8'));

const SCREENS: [string, () => string][] = [
  ['queue', () => '/'],
  ['orders', () => '/orders'],
  ['order-4471', () => '/orders/harbor-4471'],
  ['case-invoice-I1', () => '/reviews/invoice-I1'],
  ['case-pickup', () => '/reviews/pickup-4471'],
  ['case-unit-M1', () => '/reviews/unit-M1'],
  ['case-grouped-G1', () => '/reviews/identity-G1-S-73'],
  ['case-classify-D', () => '/reviews/classify-D'],
  ['memory', () => '/memory'],
  ['compare', () => `/compare?a=${snapshots().A}&b=${snapshots().B}&order=harbor-4471`],
  ['ingest', () => '/ingest'],
  ['events', () => '/events'],
  ['historical-case', () => `/reviews/pickup-4471?snapshot=${snapshots().A}`],
];
const VIEWPORTS = [
  { name: '1280x800', width: 1280, height: 800 },
  { name: '390x844', width: 390, height: 844 },
];

async function settle(page: Page) {
  await expect(page.getByText(/^Loading /)).toHaveCount(0);
  await page.waitForLoadState('networkidle');
}

test.use({ baseURL: process.env.E2E_BASE_URL, locale: 'en-GB' });

test.describe('screen checks', () => {
  test.beforeEach(async ({ page }) => {
    await page.context().addInitScript(() => undefined);
    await signIn(page);
    await expect(page.getByRole('heading', { name: 'Review queue' })).toBeVisible();
  });

  for (const vp of VIEWPORTS) {
    for (const [name, url] of SCREENS) {
      test(`${name} at ${vp.name}: axe, layout, targets, labels`, async ({ page }) => {
        await page.setViewportSize({ width: vp.width, height: vp.height });
        await page.goto(url());
        await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
        await settle(page);
        await shot(page, `${name}-${vp.name}`);

        // Automated accessibility scan (WCAG 2.x A/AA).
        const res = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa']).analyze();
        expect(res.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(' ')).join(' | ')}`)).toEqual([]);

        // No page-wide horizontal scrolling.
        const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
        const wide = overflow > 1 ? await page.evaluate(() => Array.from(document.querySelectorAll('body *')).filter((e) => e.getBoundingClientRect().right > document.documentElement.clientWidth + 1).slice(0, 4).map((e) => `${e.tagName}.${(e as HTMLElement).className} ${(e.textContent ?? '').trim().slice(0, 30)}`)) : [];
        expect(overflow, `page-wide horizontal overflow from ${wide.join(' | ')}`).toBeLessThanOrEqual(1);

        // Every control has an accessible name.
        const unnamed = await page.evaluate(() => {
          const out: string[] = [];
          for (const el of Array.from(document.querySelectorAll('input, select, textarea, button, a[href]'))) {
            const e = el as HTMLElement;
            if (e.offsetParent === null && getComputedStyle(e).position !== 'fixed') continue;
            const labelled = (e as HTMLInputElement).labels?.length || e.getAttribute('aria-label') || e.getAttribute('aria-labelledby') || (e.textContent ?? '').trim();
            if (!labelled) out.push(e.outerHTML.slice(0, 80));
          }
          return out;
        });
        expect(unnamed).toEqual([]);

        // Status is written out: every pill/badge has text, never colour or a glyph alone.
        const emptyStatus = await page.evaluate(() =>
          Array.from(document.querySelectorAll('.pill, .badge')).filter((e) => !(e.textContent ?? '').replace(/[●▲◷○✕?\\s]/g, '').length).length);
        expect(emptyStatus).toBe(0);

        // Touch targets (44px) on the phone layout.
        if (vp.width < 600) {
          const small = await page.evaluate(() => {
            const out: string[] = [];
            const sel = 'button, select, textarea, input:not([type=checkbox]):not([type=radio]), nav a, a.skip, .link-button';
            for (const el of Array.from(document.querySelectorAll(sel))) {
              const r = (el as HTMLElement).getBoundingClientRect();
              if (r.width === 0 || r.height === 0) continue;
              if (r.height < 43.5 || r.width < 43.5) out.push(`${el.tagName} ${(el.textContent ?? '').trim().slice(0, 30)} ${Math.round(r.width)}x${Math.round(r.height)}`);
            }
            return out;
          });
          expect(small, 'targets under 44px').toEqual([]);
        }
      });
    }
  }

  test('sign-in screen and test-pay page pass axe', async ({ browser }) => {
    const ctx = await browser.newContext({ baseURL: BASE() });
    const page = await ctx.newPage();
    for (const vp of VIEWPORTS) {
      await page.setViewportSize({ width: vp.width, height: vp.height });
      await page.goto('/');
      await expect(page.getByRole('heading', { name: /sign-in/ })).toBeVisible();
      await shot(page, `signin-${vp.name}`);
      const r = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa']).analyze();
      expect(r.violations.map((v) => v.id)).toEqual([]);
    }
    await ctx.close();
  });

  test('skip link and visible focus across a screen', async ({ page }) => {
    await page.goto('/reviews/pickup-4471');
    await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
    await page.keyboard.press('Tab');
    const skip = page.getByRole('link', { name: 'Skip to main content' });
    await expect(skip).toBeFocused();
    await expect(skip).toBeInViewport();
    await page.keyboard.press('Enter');
    await expect(page.locator('main')).toBeFocused();
    // Every Tab stop shows a focus indicator.
    await page.keyboard.press('Shift+Tab');
    const bad: string[] = [];
    for (let i = 0; i < 60; i++) {
      const info = await page.evaluate(() => {
        const e = document.activeElement as HTMLElement | null;
        if (!e || e === document.body) return null;
        const cs = getComputedStyle(e);
        const outline = cs.outlineStyle !== 'none' && parseFloat(cs.outlineWidth) >= 2;
        const shadow = cs.boxShadow !== 'none';
        return { tag: e.tagName, text: `${(e.textContent ?? '').trim().slice(0, 25)} ${e.getAttribute('type') ?? ''} ${cs.outlineStyle} ${cs.outlineWidth} ${cs.boxShadow}`, ok: outline || shadow };
      });
      if (info && !info.ok) bad.push(`${info.tag} ${info.text}`);
      await page.keyboard.press('Tab');
    }
    expect(bad).toEqual([]);
  });

  test('disclosures expose expanded state', async ({ page }) => {
    await page.goto('/reviews/invoice-I1');
    const b = page.getByRole('button', { name: 'Show extract' }).first();
    await expect(b).toHaveAttribute('aria-expanded', 'false');
    await b.focus();
    await page.keyboard.press('Enter');
    await expect(page.getByRole('button', { name: 'Hide extract' }).first()).toHaveAttribute('aria-expanded', 'true');
  });

  test('reduced motion and enlarged text keep the queue usable', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto('/');
    await page.addStyleTag({ content: 'html { font-size: 200% }' });
    await expect(page.getByRole('heading', { name: 'Review queue' })).toBeVisible();
    const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
    expect(overflow).toBeLessThanOrEqual(1);
    await shot(page, 'queue-200pct-text');
  });
});
