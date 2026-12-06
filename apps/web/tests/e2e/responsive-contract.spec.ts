import { test, expect, type Page } from '@playwright/test';

/**
 * Responsive + accessibility CONTRACT — Task #23 Stage 3.
 *
 * Why this file exists: the screenshot specs capture what the app LOOKS like, and
 * the functional specs assert behaviour. Neither asserts the playbook's Stage 3
 * guard — `document.documentElement.scrollWidth <= window.innerWidth` at every
 * viewport — so "12/12 passed" previously meant only "the twelve written
 * assertions passed", not "there is no horizontal overflow at 375px". Static PNGs
 * also cannot show hover, focus-visible, or tab order at all.
 *
 * This spec turns those into driven, computed measurements so dimensions 6, 8 and
 * 9 are verified rather than inferred.
 */

const VIEWPORTS = [
  { name: 'desktop-1440', width: 1440, height: 900 },
  { name: 'tablet-768', width: 768, height: 1024 },
  { name: 'mobile-375', width: 375, height: 812 },
];

async function waitForHealthyBackends(page: Page) {
  await expect(page.getByTestId('health-status-ledger')).toHaveAttribute(
    'data-state',
    'online',
  );
  await expect(page.getByTestId('health-status-forensics')).toHaveAttribute(
    'data-state',
    'online',
  );
}

/** Interactive controls whose touch target the rubric measures. */
const INTERACTIVE = 'button, a[href], input, select, textarea, [role="button"]';

for (const vp of VIEWPORTS) {
  test.describe(`${vp.name} (${vp.width}x${vp.height})`, () => {
    test.use({ viewport: { width: vp.width, height: vp.height } });

    test(`no horizontal document overflow at ${vp.name}`, async ({ page }) => {
      await page.goto('/');
      await waitForHealthyBackends(page);

      // The playbook's Stage 3 guard, run as code on the WHOLE document.
      const overflow = await page.evaluate(() => ({
        scrollWidth: document.documentElement.scrollWidth,
        innerWidth: window.innerWidth,
        offenders: Array.from(document.querySelectorAll('*'))
          .filter((el) => {
            const r = el.getBoundingClientRect();
            return r.width > 0 && r.right > window.innerWidth + 1;
          })
          .slice(0, 5)
          .map((el) => {
            const r = el.getBoundingClientRect();
            return `${el.tagName.toLowerCase()}.${(el.className || '')
              .toString()
              .split(' ')
              .slice(0, 3)
              .join('.')} right=${Math.round(r.right)}`;
          }),
      }));

      expect(
        overflow.scrollWidth,
        `document overflows by ${overflow.scrollWidth - overflow.innerWidth}px; offenders: ${overflow.offenders.join(' | ')}`,
      ).toBeLessThanOrEqual(overflow.innerWidth);
    });

    test(`touch targets >= 44px at ${vp.name}`, async ({ page }) => {
      await page.goto('/');
      await waitForHealthyBackends(page);

      const small = await page.evaluate((selector) => {
        const out: string[] = [];
        document.querySelectorAll(selector).forEach((el) => {
          // Chart interiors are not touch targets. The benchmark plot renders one
          // <g role="button" tabIndex={-1}> per data point — a hover hit-region on
          // a dense scatter, not a control. They are deliberately excluded from the
          // tab order, and the plot carries role="img" plus a text tooltip and a
          // legend as the accessible path. A 44px target per point would overlap its
          // neighbours. Excluded by a STATED RULE, not to make this test quiet.
          if (el.closest('svg')) return;

          // A native radio/checkbox is a 13px hit box by design; the label that
          // wraps it is the real target, so measure the label.
          const input = el as HTMLInputElement;
          const isRadioOrCheck =
            input.type === 'radio' || input.type === 'checkbox';
          const measured = (
            isRadioOrCheck && el.closest('label')
              ? el.closest('label')
              : el
          ) as HTMLElement;

          const r = measured.getBoundingClientRect();
          if (r.width === 0 && r.height === 0) return; // not rendered
          if (measured.getAttribute('aria-hidden') === 'true') return;
          if (measured.closest('[aria-hidden="true"]')) return;
          const style = getComputedStyle(measured);
          if (style.display === 'none' || style.visibility === 'hidden') return;

          const min = Math.min(r.width, r.height);
          if (min < 44) {
            const label =
              measured.closest('label')?.textContent?.trim().slice(0, 22) || '';
            const named = measured as HTMLElement & { name?: string };
            out.push(
              `${measured.tagName.toLowerCase()}${label ? `[${label}]` : ''} ${
                (measured.textContent || '').trim().slice(0, 20)
              } = ${Math.round(min)}px  id=${named.id || named.name || '-'} cls=${(
                measured.getAttribute('class') || ''
              ).slice(0, 40)}`,
            );
          }
        });
        return out;
      }, INTERACTIVE);

      expect(
        small,
        `touch targets under 44px: ${small.slice(0, 8).join(' | ')}`,
      ).toEqual([]);
    });

    test(`keyboard focus ring is visible at ${vp.name}`, async ({ page }) => {
      await page.goto('/');
      await waitForHealthyBackends(page);

      // Drive focus with the keyboard and read the COMPUTED outline — static PNGs
      // cannot show this, and `outline: none` would pass every visual check.
      await page.keyboard.press('Tab');
      const ring = await page.evaluate(() => {
        const el = document.activeElement;
        if (!el || el === document.body) return null;
        const s = getComputedStyle(el);
        return {
          tag: el.tagName.toLowerCase(),
          outlineWidth: s.outlineWidth,
          outlineStyle: s.outlineStyle,
        };
      });

      expect(ring, 'keyboard focus did not land on an element').not.toBeNull();
      expect(
        ring!.outlineStyle !== 'none' && parseFloat(ring!.outlineWidth) > 0,
        `focus ring missing on ${ring!.tag}: outline=${ring!.outlineStyle} ${ring!.outlineWidth}`,
      ).toBe(true);
    });
  });
}