import {expect, test} from '@playwright/test'
import {snapshot} from './data'

test.beforeEach(async ({page}) => {
  await page.addInitScript(initial => {
    let maximized = false
    const calls: string[] = []
    const internals = {
      metadata: {currentWindow:{label:'main'}, currentWebview:{label:'main'}},
      transformCallback(callback: (event: unknown) => void) {
        Object.assign(window,{update: callback})
        return 1
      },
      async invoke(cmd: string, data: {preferences: string; snapshot: unknown}) {
        calls.push(cmd)
        if (cmd === 'state') return {snapshot:initial, busy:false, preferences:localStorage.prefs, autostart:true}
        if (cmd === 'save_preferences') localStorage.prefs = data.preferences
        if (cmd === 'toggle_expand') maximized = !maximized
        if (cmd === 'plugin:window|is_maximized') return maximized
        if (cmd === 'download') localStorage.file = JSON.stringify(data.snapshot)
        return true
      }
    }
    Object.assign(window, {__TAURI_INTERNALS__:internals,calls})
  }, snapshot)
  await page.goto('/')
  await expect(page.locator('#fixed')).toContainText('Principal')
})

test('independent pins, custom order, sorting, restart, groups and keyboard access', async ({page}) => {
  const btn = (name:string) => page.getByRole('button',{name,exact:true})
  await btn('Options for Agra').click()
  await btn('Pin').click()
  await expect(page.locator('#pinned')).toContainText('Agra')
  await btn('Grouped').click()
  await expect(page.locator('#pinned')).toBeEmpty()
  await expect(page.locator('[data-id="Telangana"]')).toContainText('Telangana › Hyderabad')
  await expect(btn('Telangana')).toHaveCount(0)
  await page.getByRole('searchbox').fill('Mumbai')
  await btn('Maharashtra').click()
  await expect(page.locator('.child')).toHaveCount(5)
  await page.locator('[data-id="Maharashtra"]').click({button:'right'})
  await btn('Pin').click()
  await expect(page.locator('#pinned .child')).toHaveCount(5)
  await btn('Individual').click()
  await btn('Sort by Pending').click()
  const regular = page.locator('#regular .data')
  await expect(regular.first()).toContainText('Cuttack')
  await btn('Options for Cuttack').click()
  await btn('Move rows').click()
  await page.keyboard.press('ArrowDown')
  await btn('Done').click()
  await expect(regular.first()).toContainText('Delhi')
  await btn('Sort by Filed').click()
  await page.reload()
  await btn('Restore order').click()
  await expect(regular.first()).toContainText('Delhi')
  await expect(page.locator('#pinned')).toContainText('Agra')
})

test('layout at 150% scale and both themes, including long labels and large figures', async ({page}) => {
  await page.locator('#grouped').click()
  await page.emulateMedia({colorScheme:'dark'})
  await expect(page.locator('html')).toHaveCSS('background-color','rgb(35, 33, 31)')
  await page.locator('#settings').click()
  await page.getByRole('checkbox').uncheck()
  await page.getByText('Light',{exact:true}).click()
  await expect(page.locator('html')).toHaveCSS('background-color','rgb(255, 254, 250)')
  await page.getByRole('button',{name:'Sort by Registered'}).click()
  for (const [width,height] of [[630,497],[500,340],[1280,752]]) {
    await page.setViewportSize({width,height})
    await page.locator('#regular').evaluate(el => el.scrollTop = el.scrollHeight)
    await expect(page.locator('#titles')).toBeInViewport()
    await expect(page.locator('#fixed')).toBeInViewport()
    await expect(page.locator('footer')).toBeInViewport()
    expect(await page.evaluate(() => [...document.querySelectorAll('body, .grid, .grid > *, #titles button, #stamp')]
      .filter(x => x.scrollWidth > x.clientWidth + 1 || x.scrollHeight > x.clientHeight + 1)
      .map(x => x.outerHTML.slice(0,140)))).toEqual([])
  }
  await page.locator('#expand').click()
  await expect(page.locator('#expand')).toHaveText('Compact view')
})

test('drag in a section, stale row detail and displayed snapshot export', async ({page}) => {
  await page.locator('.old').hover()
  await expect(page.locator('#stamp')).toHaveText('Cuttack · 25 Dec 2026 · 23:40:00 IST')
  await page.locator('#individual').hover()
  await expect(page.locator('#stamp')).toContainText('Collected')
  await page.locator('[data-id="agra"]').click({button:'right'})
  await page.getByText('Move rows').click()
  await page.locator('.handle').first().dragTo(page.locator('.handle').nth(2))
  await expect(page.locator('#regular .data').nth(2)).toContainText('Agra')
  await page.locator('#done').click()
  await page.getByRole('searchbox').fill('Delhi')
  await page.locator('#download').click()
  await page.evaluate(payload => (window as any).update({payload}), {snapshot:{...snapshot,revision:9},busy:true})
  expect(await page.evaluate(() => JSON.parse(localStorage.file))).toEqual(snapshot)
  expect(await page.evaluate(() => (window as any).calls)).not.toContain('refresh')
  await expect(page.locator('#refresh')).toHaveAttribute('aria-busy','true')
})
