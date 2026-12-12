---
name: Pecunia
description: A light operations desk for checking amounts against evidence.
colors:
  bg: "oklch(99% 0.003 250)"
  surface: "oklch(100% 0 0)"
  surface-2: "oklch(97.5% 0.004 250)"
  border: "oklch(91% 0.006 250)"
  border-strong: "oklch(84% 0.008 250)"
  text: "oklch(24% 0.015 255)"
  text-2: "oklch(48% 0.015 255)"
  text-3: "oklch(55% 0.012 255)"
  accent: "oklch(52% 0.13 245)"
  accent-text: "oklch(46% 0.13 245)"
  accent-soft: "oklch(95% 0.03 245)"
  accent-hover: "oklch(47% 0.13 245)"
  on-accent: "oklch(100% 0 0)"
  ok: "oklch(55% 0.12 150)"
  ok-soft: "oklch(96% 0.03 150)"
  ok-text: "oklch(45% 0.12 150)"
  pending: "oklch(60% 0.12 75)"
  pending-soft: "oklch(96% 0.04 85)"
  pending-text: "oklch(47% 0.10 70)"
  error: "oklch(55% 0.16 25)"
  error-soft: "oklch(96% 0.03 25)"
  error-text: "oklch(48% 0.16 25)"
typography:
  body:
    fontFamily: '-apple-system, BlinkMacSystemFont, "PingFang SC", "Hiragino Sans GB", "Noto Sans SC", "Microsoft YaHei", sans-serif'
    fontSize: "14px"
    fontWeight: 400
    lineHeight: 1.5
  title:
    fontSize: "24px"
    fontWeight: 600
    lineHeight: 1.3
  section:
    fontSize: "16px"
    fontWeight: 600
    lineHeight: 1.3
  group:
    fontSize: "14px"
    fontWeight: 600
    lineHeight: 1.3
rounded:
  control: "6px"
  card: "10px"
spacing:
  gap: "8px"
  inset: "16px"
  gutter: "24px"
---
# Pecunia visual system

## Overview

**Creative North Star: "The answer beside its evidence"**

Keep the quiet light surfaces, compact typography and ink-blue actions of the existing operations desk. An operator scanning the review queue should notice the discrepancy first, inspect its evidence beside the editable supplier-query draft, then return to the same point in the queue.

The frontmatter records the reference stylesheet at `/home/dbk/frontend/datasette/static/mthub.css`. The error family reuses its refund colors in a proposed new role. The spacing names describe recurring measures. Pecunia's behaviors below are proposals. There is no rendered Pecunia UI yet.

## Colors

- **Primary.** Use accent for the main action and focus ring, accent-hover for pointer feedback and on-accent for the button label. Underline inline evidence links in accent-text. Reserve accent-soft for selected context.
- **Status.** Place each family's text on its soft background. Green marks a confirmed check, amber marks pending work or a held estimate, red identifies a failed capture or a discrepancy. Use words and a sign on deltas so color is optional.
- **Neutral.** Set white surfaces on the cool ground. Use surface-2 for table headers, border for row separation and border-strong for controls. Keep amounts in text and context in text-2. Reserve text-3 for nonessential decoration. Check contrast on rendered pairs and darken functional text when necessary.

## Typography

Use the system stack throughout. Give the page one title, sections a short heading and subordinate groups a compact label. Keep secondary labels at 12–13px. Use tabular figures for amounts, timestamps and split percentages. Right-align money columns with consistent two-place EUR formatting. Permit long IDs to wrap and expose the full value for copying.

**The amount rule.** Name the measure beside the number. “Balance due €300.00” and “Projected margin €300.00” must remain distinguishable even when stacked.

## Layout

Keep the existing centered 1200px maximum shell and desktop gutters. Align checks, the review queue and tables to one left edge. At narrow widths, wrap context controls, stack each row in label/value pairs and put evidence below its owning amount. Preserve reading order across breakpoints. See [screen briefs](docs/experience-design.md) for the 1280px and 390px checks.

## Elevation & Depth

Use a single hairline between adjacent records. Reserve the reference's faint 1px-offset shadow for a floating menu when overlap needs clarification. Use inline disclosure for evidence so the related amount stays in view.

## Shapes

Keep controls gently rounded and give a whole checking card the larger radius. Leave interior table rows square. Maintain at least 44 × 44px touch targets, including disclosure controls and inline actions.

## Components

The reference patterns are the top bar, freshness label, checking cards, action rows and linked evidence. Extend them as follows.

| Pattern | Proposed Pecunia behavior |
| --- | --- |
| Context bar | Keep “Synthetic data”, selected snapshot and capture time visible. Give historical mode a written warning and a return link. |
| Check | Lead with a verdict such as “1 invoice mismatch”. Put the amount and affected booking directly below. |
| Review queue | Make discrepancies, unconfirmed facts and drafts awaiting approval the default home. Name the next task and show the affected booking and source health. |
| Evidence and draft | Place cited evidence beside an editable draft, with human approval on the same screen. Label an approved draft “Ready for manual sending”; show a stale state when relevant evidence changes. |
| Case decision | Keep conflicting claims and the scoped human decision together. A pickup decision and a cost dispute have separate states. |
| Company memory | Show the evidence, scope and approval for a proposed rule, and make promotion from a case an explicit action. |
| Competitor offer | Show source, observation time, match confidence and a side-by-side comparison of date, capacity, inclusions, price and availability. Offer a human review action; never imply automatic repricing. |
| Evidence disclosure | Start with channel, time and reference. Expand to a sanitized fact and source locator. Preserve focus on collapse. |
| History comparison | Align earlier, later and signed change by measure. Label the time of each observation. |
| Source portal | Give the merchant a plain text masthead and compact document tables. Omit Pecunia navigation, checks and agent controls. |

Use the reference 2px focus outline with 2px separation. Keep any brief hover transition local to the control. Respect reduced motion by removing transitions. Announce new results without moving focus.

## Do's and Don'ts

- Do show a written state next to every uncertain amount.
- Do preserve the selected snapshot when following an evidence link.
- Don't turn unknown values into zero, or use a check mark alone to imply settlement.
- Don't represent a link creation as a completed payment, a draft approval as a resolved dispute, or either as an outbound message.
- Don't add decorative charts, new logo treatments or large empty hero areas to the review flow.
