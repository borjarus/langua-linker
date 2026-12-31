import { expect, test } from '@playwright/test'
import { en } from '../src/locales/en'
import { openWithPreferences } from './layout'

// Holding a free spot of the study card opens the rating bar. Real touch input needs CDP (Chromium).
test.use({ viewport: { width: 384, height: 780 }, hasTouch: true })

for (const textScale of ['normal', 'huge'] as const) {
  test(`hold the card to rate it, ${textScale} text`, async ({ page, browserName }) => {
    test.skip(browserName !== 'chromium', 'touch input over CDP')
    await openWithPreferences(page, '/home', { language: 'en', theme: 'light', textScale })
    await page.getByRole('button', { name: en.dashboard.studyAll }).click()
    const reveal = page.getByRole('button', { name: en.study.showAnswer })
    await expect(reveal).toBeVisible()

    // The left edge of the front: inside the padding of the card, away from text and controls.
    const front = page.locator('.front')
    await front.evaluate((element) => element.scrollIntoView({ block: 'center' }))
    const card = (await page.locator('.card').boundingBox())!
    const box = (await front.boundingBox())!
    const point = { x: card.x + 10, y: box.y + box.height / 2 }
    const cdp = await page.context().newCDPSession(page)
    await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [point] })
    const bar = page.locator('.reactions')
    await expect(bar).toBeVisible()
    await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] })

    await expect(page.locator('.back')).toBeVisible()
    await expect(bar).toBeInViewport({ ratio: 0.99 })
    const tops = await bar.getByRole('button').evaluateAll((buttons) => buttons.map((button) => Math.round(button.getBoundingClientRect().top)))
    expect(new Set(tops).size).toBe(textScale === 'normal' ? 1 : 2)
    if (process.env.SHOTS) await page.waitForTimeout(250).then(() => page.screenshot({ path: `${process.env.SHOTS}/final-${textScale}.png` }))

    await bar.getByRole('button', { name: new RegExp(`^${en.study.ratings.Good}`) }).tap()
    await expect(reveal).toBeVisible()
    await expect(bar).toHaveCount(0)
  })
}
