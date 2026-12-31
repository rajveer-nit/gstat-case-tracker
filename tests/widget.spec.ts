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
      async invoke(cmd: string, data: {preferences: string; snapshot: unknown; enabled: boolean}) {
        calls.push(cmd)
        if (cmd === 'state') return {snapshot:initial, busy:false, preferences:localStorage.prefs, autostart:true, pinned:localStorage.pin === 'true'}
        if (cmd === 'set_pinned') localStorage.pin = String(data.enabled)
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
  await expect(page.locator('#principal')).toContainText('Principal')
})

test('widget pin persists independently and is only offered in compact view', async ({page}) => {
  const pin = page.getByRole('button', {name:'Always on top'})
  await expect(pin).toHaveAttribute('aria-pressed', 'false')
  await pin.click()
  await expect(pin).toHaveText('On top')
  await page.reload()
  await expect(pin).toHaveAttribute('aria-pressed', 'true')
  await page.locator('#expand').click()
  await expect(pin).toBeHidden()
  await page.locator('#expand').click()
  await expect(pin).toHaveText('On top')
  await pin.click()
  await page.reload()
  await expect(pin).toHaveText('Desktop')
  await expect(pin).toBeEnabled()
  await expect(pin).toHaveAttribute('aria-pressed', 'false')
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
    await page.locator('#rows').evaluate(el => el.scrollTop = el.scrollHeight)
    await expect(page.locator('#titles')).toBeInViewport()
    await expect(page.locator('#regular .data').last()).toBeInViewport()
    await expect(page.locator('footer')).toBeInViewport()
    expect(await page.evaluate(() => [...document.querySelectorAll('body, .grid, .grid > *, #titles button, #stamp')]
      .filter(x => x.scrollWidth > x.clientWidth + 1 || x.scrollHeight > x.clientHeight + 1)
      .map(x => x.outerHTML.slice(0,140)))).toEqual([])
  }
  await page.locator('#expand').click()
  await expect(page.locator('#expand')).toHaveText('Compact view')
})

test('Principal, pins and regular rows share one scroll area at every size', async ({page}) => {
  // Include enough unpinned rows to move even an expanded pinned group off the largest screen.
  const extra = Array.from({length: 20}, (_, i) => `Test ${i}`)
  const full = {
    revision: snapshot.revision + 1,
    rows: [...snapshot.rows, ...extra.map(id => ({
      ...snapshot.rows[0], bench: {id, name:id, jurisdiction:id, path:'/'}
    }))],
    groups: [...snapshot.groups, ...extra.map(name => ({
      ...snapshot.groups[0], name, members:[name]
    }))]
  }
  await page.evaluate(() => {
    localStorage.prefs = JSON.stringify({
      individual:{pins:['delhi']}, grouped:{pins:['Maharashtra']}, expanded:['Maharashtra']
    })
  })
  await page.reload()
  await expect(page.locator('#pinned')).toContainText('Delhi')
  const update = () => page.evaluate(payload => (window as any).update({payload}), {snapshot:full,busy:true})
  await update()
  const rows = page.locator('#rows')
  const back = page.getByRole('button', {name:'Back to top'})
  for (const mode of ['individual','grouped']) {
    await page.locator('#' + mode).click()
    const pinned = mode === 'individual' ? 'Delhi' : 'Maharashtra'
    await expect(rows.locator('.data').first()).toContainText('Principal')
    await expect(rows.locator('.data').nth(1)).toContainText(pinned)
    await expect(rows.locator('#pinned .child')).toHaveCount(mode === 'individual' ? 0 : 5)
    for (const [width,height] of [[500,340],[630,530],[1280,752]]) {
      await page.setViewportSize({width,height})
      await expect(back).toBeHidden()
      await rows.evaluate(el => el.scrollTop = el.scrollHeight)
      await expect(page.locator('#principal')).not.toBeInViewport()
      await expect(page.locator('#pinned')).not.toBeInViewport()
      await expect(rows.locator('#regular .data').last()).toBeInViewport({ratio:0.95})
      await expect(page.locator('#titles')).toBeInViewport({ratio:1})
      await expect(page.locator('footer')).toBeInViewport({ratio:1})
      await expect(back).toBeVisible()
      await update()
      await expect(rows.locator('#regular .data').last()).toBeInViewport({ratio:0.95})
      await back.click()
      await expect(page.locator('#principal')).toBeInViewport({ratio:1})
      await expect(rows.locator('.data').nth(1)).toBeInViewport({ratio:1})
    }
  }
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
