// Drives the real Daybreak program: real back end, worker and database, in a temporary data folder.
// Only the test handlers made for Daybreak are run. Usage: node e2e/app.mjs [path to daybreak.exe] [screenshot folder]
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { mkdtempSync, mkdirSync, readFileSync, rmSync } from 'node:fs'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { chromium } from 'playwright-core'

const root = resolve(import.meta.dirname, '../..')
const exe = resolve(process.argv[2] ?? join(root, 'target/debug/daybreak.exe'))
const shots = process.argv[3] && resolve(process.argv[3])
if (shots) mkdirSync(shots, { recursive: true })
const dir = mkdtempSync(join(tmpdir(), 'daybreak-e2e-'))
const port = await new Promise((done) => { const s = createServer().listen(0, '127.0.0.1', () => { const p = s.address().port; s.close(() => done(p)) }) })
const env = { ...process.env, DAYBREAK_DATA_DIR: join(dir, 'data'), WEBVIEW2_USER_DATA_FOLDER: join(dir, 'webview'), WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}` }
let app, browser, page
const problems = []

async function open() {
  app = spawn(exe, [], { env, stdio: 'inherit' })
  for (let i = 0; ; i++) {
    try { browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`); break } catch (e) { if (i > 60) throw e; await new Promise((r) => setTimeout(r, 250)) }
  }
  page = browser.contexts()[0].pages()[0] ?? (await browser.contexts()[0].waitForEvent('page'))
  page.setDefaultTimeout(8000)
  page.on('pageerror', (e) => problems.push(`page error: ${e.message}`))
  page.on('console', (m) => { if (m.type() === 'error') problems.push(`console: ${m.text()}`) })
  await page.locator('h1').waitFor()
}
async function close() {
  await browser?.close().catch(() => {})
  const gone = app && app.exitCode === null ? new Promise((r) => app.once('exit', r)) : null
  app?.kill()
  await gone
}
const main = () => page.locator('main')
const click = (name, scope = page) => scope.getByRole('button', { name, exact: true }).first().click()
const tab = async (name) => { await click(name, page.locator('nav')); await page.locator(`nav [aria-current=page]:text-is("${name}")`).waitFor() }
const see = (text, scope = main()) => scope.getByText(text).first().waitFor()
const sizes = { wide: [1080, 780], narrow: [360, 740], zoomed: [540, 390] }
async function look(name) {
  const cdp = await page.context().newCDPSession(page)
  for (const [label, [width, height]] of Object.entries(sizes)) {
    await cdp.send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false })
    const over = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)
    assert.ok(over <= 0, `${name} at ${label} overflows sideways by ${over}px`)
    if (shots && label !== 'zoomed') await page.screenshot({ path: join(shots, `${name}-${label}.png`), fullPage: true })
  }
  await cdp.send('Emulation.clearDeviceMetricsOverride')
  await cdp.detach()
}
let step = ''
const check = async (name, work) => { step = name; await work(); console.log(`ok  ${name}`) }

// The sample report moved to recent days, so the storage limit does not drop it.
function report(extra = '') {
  const now = new Date()
  const shift = Math.floor((Date.UTC(now.getFullYear(), now.getMonth(), now.getDate()) - Date.UTC(2026, 2, 10)) / 86400000) - 1
  return readFileSync(join(root, 'fixtures/sample-sleepstudy.xml'), 'utf8')
    .replace('</ScenarioInstances>', `${extra}</ScenarioInstances>`)
    .replace(/2026-03-\d\d/g, (d) => new Date(Date.parse(d) + shift * 86400000).toISOString().slice(0, 10))
}
const NAP = '<OsStateInstance Type="Sleep" TimeStamp="2026-03-10T13:00:00Z" LocalTimestamp="2026-03-10T13:00:00" Duration="12000000000" Ac="0" BatteryCountChanged="0" EntryRemainingCapacity="42000" EntryFullCapacity="60000" ExitRemainingCapacity="41700" ExitFullCapacity="60000"/>'
async function importFile(name, text) {
  const chooser = page.waitForEvent('filechooser')
  await click('Import sleep report', main())
  await (await chooser).setFiles({ name, mimeType: 'text/xml', buffer: Buffer.from(text) })
}
async function runTest(handler) {
  await page.locator('#handler').selectOption(handler)
  await page.locator('#run').click()
  await page.locator('#run:enabled').waitFor({ timeout: 15000 })
}

try {
  await open()
  await check('a first launch opens Start with nothing stored', async () => {
    assert.equal(await page.locator('nav [aria-current=page]').innerText(), 'Start')
    assert.equal(await page.title(), 'Start - Daybreak')
    await page.locator('.skip').focus()
    await page.keyboard.press('Enter')
    await page.locator('main:focus').waitFor()
    // Only looked at: choosing it would open the Windows permission prompt.
    const caps = await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('capabilities'))
    assert.equal(await main().getByRole('button', { name: 'Get report from Windows', exact: true }).count(), caps.modern_standby === false ? 0 : 1)
    await look('start')
    await tab('Morning report')
    await see('No nights are stored yet.')
    await look('morning-empty')
  })
  await check('the sample is labelled on every screen and cannot be changed', async () => {
    await tab('Start')
    await click('Open sample')
    await see('Battery during sleep')
    for (const [name, file] of [['Morning report', 'morning'], ['SleepLens', 'sleeplens'], ['MenuBench', 'menubench'], ['Retest', 'retest'], ['History', 'history']]) {
      await tab(name)
      await page.locator('header strong:text-is("Sample data")').waitFor()
      for (const word of ['Run test', 'Delete', 'Delete everything', 'Test after next wake']) assert.equal(await main().getByRole('button', { name: word, exact: true }).count(), 0, `${name} offers ${word}`)
      assert.equal(await page.title(), `${name} - Sample data - Daybreak`)
      if (name === 'SleepLens') {
        await see('On similar nights')
        await see('Listed on 5 of 5, whole-night median 2.5%')
      }
      if (name === 'History') {
        await main().locator('figure.trend').waitFor()
        assert.equal(await main().locator('figure.trend .trend-svg circle.dot').count(), 5)
        assert.equal(await main().locator('figure.trend .trend-svg polygon.dot.high').count(), 1)
      }
      await look(`sample-${file}`)
    }
  })
  await check('two sample nights can be compared and previewed for export', async () => {
    await main().getByLabel('Compare').nth(0).check()
    await main().getByLabel('Compare').nth(1).check()
    await click('Compare two nights')
    await see('Two nights compared')
    await look('sample-compare')
    await main().locator('.entry').first().getByRole('button', { name: /^Export/ }).click()
    const box = page.locator('dialog')
    await box.locator('pre').getByText('Sample').first().waitFor()
    assert.ok(!(await box.locator('pre').innerText()).includes('Fictional network adapter'))
    assert.ok(!(await box.locator('pre').innerText()).includes('Listed on 5 of 5'))
    await box.getByRole('checkbox').check()
    await box.locator('pre').getByText('Fictional network adapter').waitFor()
    await box.locator('pre').getByText('Listed on 5 of 5, whole-night median 2.5%').waitFor()
    if (shots) await page.screenshot({ path: join(shots, 'export.png') })
    await click('Close', box)
    await box.waitFor({ state: 'detached' })
    await click('Back to my data')
  })
  await check('files that are not sleep reports are refused', async () => {
    await importFile('x.xml', '<other/>')
    const toast = page.locator('.toast.bad')
    await toast.waitFor()
    assert.equal(await toast.getAttribute('role'), 'alert')
    await click('Dismiss')
  })
  await check('a report is imported, and importing it again adds nothing', async () => {
    await importFile('sleepstudy.xml', report())
    await see('Battery during sleep')
    await see('Added 7 nights.', page.locator('.toast'))
    assert.equal(await page.locator('header strong').count(), 0)
    await tab('Start')
    await importFile('sleepstudy.xml', report())
    await see('7 nights already stored.', page.locator('.toast'))
    await tab('SleepLens')
    await see('Battery by interval')
    await see('What to check')
    await see('Low power (hardware)')
    await click('← Previous night')
    await page.getByRole('button', { name: 'Next night →' }).and(page.locator(':enabled')).waitFor()
  })
  await check('the controlled handler is timed in the worker', async () => {
    await tab('MenuBench')
    assert.ok(!(await page.locator('.warn').isVisible()))
    await look('menubench')
    await runTest('controlled:2')
    await see('Latest result')
    const total = parseFloat((await main().locator('.big').innerText()).replace(',', ''))
    assert.ok(total > 50 && total < 2000, `total was ${total}`)
    console.log(`    slow test handler: ${total} ms`)
  })
  await check('folders, the drive and the desktop can be right-clicked', async () => {
    for (const [id, name] of [['folder', 'Folder'], ['drive', 'Windows drive'], ['folder-background', 'Empty space in a folder'], ['desktop', 'Desktop']]) {
      await page.locator('#file-type').selectOption(id)
      await page.locator('#handler option[value="controlled:1"]').waitFor({ state: 'attached' })
      await runTest('controlled:1')
      await see(new RegExp(` on ${name}, `))
    }
    await look('menubench-places')
    await page.locator('#file-type').selectOption('.txt')
  })
  await check('failure and crash are kept apart from timings', async () => {
    await runTest('controlled:4')
    await runTest('controlled:5')
    await main().getByRole('region', { name: 'Stopped and failed tests' }).waitFor()
    assert.equal(await main().getByRole('region', { name: 'Stopped and failed tests' }).locator('tbody tr').count(), 2)
    await look('menubench-results')
  })
  await check('a hung handler can be cancelled', async () => {
    await page.locator('#handler').selectOption('controlled:6')
    await page.locator('#run').click()
    await page.waitForTimeout(700)
    await click('Cancel test')
    await page.locator('#run:enabled').waitFor({ timeout: 4000 })
    await see(/ancel/, main().getByRole('region', { name: 'Stopped and failed tests' }))
  })
  await check('an installed handler needs consent before Run is offered', async () => {
    // Nothing installed is run here: the box is ticked only to see the button change, then cleared.
    const id = await page.locator('#handler option[value^="registered:"]').first().getAttribute('value').catch(() => null)
    if (!id) return console.log('    no installed handler to choose')
    await page.locator('#handler').selectOption(id)
    assert.ok(await page.locator('#run').isDisabled())
    await page.locator('.warn input').check()
    assert.ok(await page.locator('#run').isEnabled())
    await page.locator('.warn input').uncheck()
    assert.ok(await page.locator('#run').isDisabled())
  })
  await check('a before-and-after retest reaches three pairs', async () => {
    await tab('Retest')
    await page.locator('#handler').selectOption('controlled:1')
    await click('Start a before-and-after test')
    for (const role of ['before', 'after']) for (let n = 0; n < 3; n++) await click(`Run a “${role}” test (${n} so far)`)
      .then(() => page.getByRole('button', { name: `Run a “${role}” test (${n + 1} so far)` }).and(page.locator(':enabled')).waitFor({ timeout: 12000 }))
    const table = main().getByRole('region', { name: 'Pairs' })
    await table.waitFor()
    assert.equal(await table.locator('tbody tr').count(), 3)
    await look('retest')
  })
  await check('a wake test can be armed and cancelled', async () => {
    await page.locator('#handler').selectOption('controlled:1')
    await click('Test after next wake')
    await see('Put the PC to sleep when you like')
    await click('Cancel this test')
    await see('Pair incomplete: you cancelled it')
  })
  await check('a night can be deleted, and the rest survives a restart', async () => {
    await tab('History')
    assert.equal(await main().locator('.entry').count(), 7)
    await main().locator('.entry').first().getByRole('button', { name: /^Delete/ }).click()
    await click('Keep it', page.locator('dialog'))
    assert.equal(await main().locator('.entry').count(), 7)
    await main().locator('.entry').first().getByRole('button', { name: /^Delete/ }).click()
    await click('Delete', page.locator('dialog'))
    await see('Night deleted.', page.locator('.toast'))
    assert.equal(await main().locator('.entry').count(), 6)
    await look('history')
    await close()
    await open()
    assert.equal(await page.locator('nav [aria-current=page]').innerText(), 'Morning report')
  })
  await check('the keyboard reaches navigation and content', async () => {
    await page.evaluate(() => document.activeElement?.blur())
    const seen = []
    for (let i = 0; i < 12; i++) { await page.keyboard.press('Tab'); seen.push(await page.evaluate(() => document.activeElement?.textContent ?? '')) }
    assert.ok(seen.includes('Skip to content') || seen.includes('SleepLens'), seen.join(' | '))
    await page.locator('nav button', { hasText: 'SleepLens' }).focus()
    await page.keyboard.press('Enter')
    await page.locator('h1:text-is("SleepLens")').waitFor()
    assert.equal(await page.evaluate(() => document.activeElement?.tagName), 'H1')
    assert.equal(await page.locator('nav').getAttribute('aria-label'), 'Main')
    const cdp = await page.context().newCDPSession(page)
    await cdp.send('Emulation.setEmulatedMedia', { features: [{ name: 'forced-colors', value: 'active' }] })
    const over = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)
    assert.ok(over <= 0, `forced-colors overflows sideways by ${over}px`)
    await cdp.send('Emulation.setEmulatedMedia', { features: [{ name: 'forced-colors', value: 'none' }] })
    await cdp.detach()
  })
  await check('a short nap after a main sleep does not replace the morning report', async () => {
    await tab('Start')
    await importFile('sleepstudy-nap.xml', report(NAP))
    await see('23:00 – 07:00')
    await see('A shorter sleep of 20 min came after this one.')
    await look('morning-nap-skipped')
    await click('Next night →')
    await see('13:00 – 13:20')
    assert.equal(await main().getByText('A shorter sleep of 20 min came after this one.').count(), 0)
    await click('← Previous night')
    await see('A shorter sleep of 20 min came after this one.')
    await click('← Previous night')
    await main().getByText('A shorter sleep of 20 min came after this one.').waitFor({ state: 'detached' })
    await see('−4.5 pts')
    await tab('History')
    await main().locator('figure.trend').waitFor()
    await see('Short sleep', main().locator('.entry').first())
    assert.equal(await main().locator('.entry').count(), 8)
    await see('Showing 8 of 8 nights.')
    // Each History Compare checkbox must have a distinct accessible name for screen readers.
    const compareLabels = await main().locator('.entry input[type=checkbox]').evaluateAll((els) => els.map((e) => e.getAttribute('aria-label')))
    assert.equal(new Set(compareLabels).size, compareLabels.length, `duplicate checkbox labels: ${compareLabels}`)
    await page.locator('#filter').selectOption('long')
    assert.equal(await main().locator('.entry').count(), 7)
    await see('Showing 7 of 8 nights.')
    await page.locator('#filter').selectOption('')
    assert.equal(await main().locator('.entry').count(), 8)
    const cdp = await page.context().newCDPSession(page)
    await cdp.send('Emulation.setEmulatedMedia', { features: [{ name: 'forced-colors', value: 'active' }] })
    assert.ok((await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)) <= 0, 'history forced-colors overflows')
    if (shots) await page.screenshot({ path: join(shots, 'history-forced-colors.png'), fullPage: true })
    await cdp.send('Emulation.setEmulatedMedia', { features: [{ name: 'forced-colors', value: 'none' }] })
    await cdp.detach()
    await look('history-with-nap')
  })
  await check('everything can be deleted', async () => {
    await tab('History')
    await click('Delete everything', main())
    await click('Delete everything', page.locator('dialog'))
    await see('Everything was deleted.', page.locator('.toast'))
    await see('No nights are stored yet.')
  })
  assert.deepEqual(problems, [], 'the page reported errors')
  console.log('All checks passed.')
} catch (e) {
  console.error(`FAILED: ${step}\n`, e)
  if (problems.length) console.error(problems)
  if (shots && page) await page.screenshot({ path: join(shots, 'failure.png') }).catch(() => {})
  process.exitCode = 1
} finally {
  await close()
  for (let i = 0; i < 20; i++) { try { rmSync(dir, { recursive: true, force: true }); break } catch { await new Promise((r) => setTimeout(r, 250)) } }
}
