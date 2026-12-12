import { expect, type Locator, type Page } from '@playwright/test';
import { KEYS } from '../support/harness';

export const BASE = (): string => process.env.E2E_BASE_URL!;

/** Voice-service call, curl style: it never goes through the browser. */
export async function voice(path: string, body: unknown, idem?: string) {
  const headers: Record<string, string> = { 'X-API-Key': KEYS.voice, 'Content-Type': 'application/json' };
  if (idem) headers['Idempotency-Key'] = idem;
  const res = await fetch(`${BASE()}${path}`, { method: 'POST', headers, body: JSON.stringify(body) });
  return { status: res.status, json: (await res.json()) as Record<string, unknown> };
}

/**
 * The app restores its demo key on load, so the sign-in form is not reachable. Put the key where the
 * app reads it (tab storage) and reload so the next requests carry it.
 */
export async function signIn(page: Page, key = KEYS.operator) {
  await page.goto('/');
  await page.evaluate((k) => sessionStorage.setItem('pecunia.operatorKey', k), key);
  await page.reload();
}

const isFocused = (l: Locator) => l.evaluate((el) => el === document.activeElement);

/** Keyboard-only navigation: press Tab (or Shift+Tab) until the target has focus. */
export async function tabTo(page: Page, target: Locator, max = 150): Promise<void> {
  await expect(target).toBeVisible();
  for (let i = 0; i < max; i++) {
    if (await isFocused(target)) return;
    await page.keyboard.press('Tab');
  }
  throw new Error(`could not reach ${target} with Tab`);
}

/** Focus by Tab, then replace the field's content using the keyboard only. */
export async function typeInto(page: Page, target: Locator, text: string): Promise<void> {
  await tabTo(page, target);
  await page.keyboard.press('Control+A');
  await page.keyboard.type(text);
}

/** Segmented inputs (date/time): focus by Tab and type the digits without select-all. */
export async function typeSegments(page: Page, target: Locator, digits: string): Promise<void> {
  await tabTo(page, target);
  await page.keyboard.type(digits);
}

export async function pressButton(page: Page, target: Locator, key: 'Enter' | 'Space' = 'Enter'): Promise<void> {
  await tabTo(page, target);
  await expect(target).toBeEnabled();
  await page.keyboard.press(key);
}

export async function check(page: Page, target: Locator): Promise<void> {
  await tabTo(page, target);
  await page.keyboard.press('Space');
  await expect(target).toBeChecked();
}

export function shot(page: Page, name: string) {
  return page.screenshot({ path: `artifacts/${name}.png`, fullPage: true });
}
