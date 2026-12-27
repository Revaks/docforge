// Run against a locally built DocForge binary with Playwright and Chromium.
// This regression uses synthetic document geometry; no OCR or external files.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');

const documentId = '0123456789abcdef0123456789abcdef';
const bounds = (x0, y0, x1, y1) => ({ x0, y0, x1, y1 });
const block = (id, kind, text, bbox) => ({
  id, kind, text, bbox,
  spans: [{ text, bold: false, italic: false, lang: null, note_ref: null }],
});

function fixture() {
  // Measured glyph bounds can be shorter than a browser line box. The dense
  // body contains substantially more text than fits using a fixed 14px font.
  const paragraph = 'The editor preserves document content in its original page rectangle. '.repeat(24).trim();
  const blocks = [
    block('p0-b000', 'paragraph', 'Синтетический автор', bounds(.36, .12, .65, .137)),
    block('p0-b001', 'paragraph', '*', bounds(.825, .195, .83, .199)),
    block('p0-b002', 'heading', 'Пример длинного заголовка в узкой области страницы', bounds(.13, .20, .82, .22)),
    block('p0-b003', 'paragraph', paragraph, bounds(.10, .30, .87, .73)),
    block('p0-b004', 'footnote', '\nСноска с сохранённым переводом строки.', bounds(.10, .80, .87, .87)),
  ];
  const cells = [
    { row: 0, column: 0, row_span: 1, column_span: 1, text: 'Item' },
    { row: 0, column: 1, row_span: 1, column_span: 1, text: 'Amount' },
    { row: 1, column: 0, row_span: 1, column_span: 1, text: 'Long description\nSecond line' },
    { row: 1, column: 1, row_span: 1, column_span: 1, text: '123.45' },
  ];
  const table = block('p1-b000', 'table', 'Item\tAmount\nLong description Second line\t123.45', bounds(.10, .10, .85, .24));
  table.table = { columns: [.1, .55, .85], rows: [.1, .155, .24], cells, borderless: true };
  return {
    id: documentId, name: 'editor-layout.pdf', title: 'Editor layout regression', kind: 'pdf', language: 'ru,en',
    createdAt: 1, updatedAt: 1, pageCount: 2, blockCount: blocks.length + 1, sourceUploadId: null,
    spec: {
      version: 1, title: 'Editor layout regression', author: '', language: 'ru,en',
      meta: { source_path: null, created_at: null, page_count: 2 },
      pages: [
        { index: 0, width_pt: 405.35, height_pt: 575.43, blocks, image: null },
        { index: 1, width_pt: 405.35, height_pt: 575.43, blocks: [table], image: null },
      ],
    },
  };
}

function waitForServer(child) {
  return new Promise((resolve, reject) => {
    let output = '';
    const timer = setTimeout(() => reject(new Error('DocForge did not start')), 20000);
    child.stdout.on('data', (data) => {
      output += String(data);
      const address = output.match(/DocForge listening on (http:\/\/127\.0\.0\.1:\d+)/);
      if (address) {
        clearTimeout(timer);
        resolve(address[1]);
      }
    });
    child.once('error', (error) => { clearTimeout(timer); reject(error); });
    child.once('exit', (code) => { clearTimeout(timer); reject(new Error(`DocForge exited with code ${code}`)); });
  });
}

async function checkFields(page, selector, expected) {
  const actual = await page.locator(selector).evaluateAll((fields) => fields.map((field) => ({
    text: field.value,
    fits: field.scrollHeight <= field.clientHeight && field.scrollWidth <= field.clientWidth,
    font: Number.parseFloat(getComputedStyle(field).fontSize),
  })));
  assert.deepEqual(actual.map((field) => field.text), expected);
  assert(actual.every((field) => field.fits), `Initial text is clipped: ${JSON.stringify(actual.map(({ fits, font }) => ({ fits, font })))}`);
}

async function run() {
  const binary = path.resolve(process.argv[2] || './target/debug/docforge');
  const data = fs.mkdtempSync(path.join(os.tmpdir(), 'docforge-editor-layout-'));
  let server;
  let browser;
  try {
    const document = fixture();
    fs.mkdirSync(path.join(data, 'documents'));
    fs.writeFileSync(path.join(data, 'documents', `${documentId}.json`), JSON.stringify(document));
    server = spawn(binary, ['ui', '--port', '0', '--data-dir', data], { stdio: ['ignore', 'pipe', 'inherit'] });
    const address = await waitForServer(server);
    browser = await chromium.launch({ executablePath: process.env.DOCFORGE_CHROMIUM_PATH || undefined });
    const context = await browser.newContext({ baseURL: address, viewport: { width: 1440, height: 900 } });
    const token = fs.readFileSync(path.join(data, 'token'), 'utf8');
    assert.equal((await context.request.post('/api/session', { data: { token } })).status(), 204);
    const page = await context.newPage();
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.goto(`/#editor/${documentId}`);
    await page.locator('.ac-block').first().waitFor();
    const initialText = document.spec.pages[0].blocks.map((item) => item.text);
    await checkFields(page, '.ac-block', initialText);
    for (let i = 0; i < 5; i++) await page.locator('#editor-zoom-out').click();
    await checkFields(page, '.ac-block', initialText);
    await page.locator('#editor-zoom-fit').click();
    await checkFields(page, '.ac-block', initialText);

    const canvas = page.locator('#editor-canvas');
    const toolbarTop = (await page.locator('.ac-toolbar').boundingBox()).y;
    const scrollable = await canvas.evaluate((element) => {
      element.scrollTop = element.scrollHeight;
      return element.scrollTop > 0;
    });
    assert(scrollable, 'Document canvas should scroll at fit-width zoom');
    assert.equal(await page.evaluate(() => window.scrollY), 0);
    assert.equal((await page.locator('.ac-toolbar').boundingBox()).y, toolbarTop);

    await page.locator('#editor-next-page').click();
    await checkFields(page, '.ac-cell', document.spec.pages[1].blocks[0].table.cells.map((cell) => cell.text));
    await page.locator('#editor-prev-page').click();

    // Edits can outgrow any fixed rectangle. The full value must remain
    // accessible, and saving/reloading must preserve the text byte-for-byte.
    const heading = page.locator('[data-block-id="p0-b002"]');
    const longText = 'Edited heading with more text than fits. '.repeat(80).trim();
    await heading.fill(longText);
    await page.locator('#editor-title').focus();
    assert(await heading.evaluate((field) => field.classList.contains('ac-field-overflow') && getComputedStyle(field).overflow === 'auto' && field.scrollHeight > field.clientHeight));
    const collapsedHeight = (await heading.boundingBox()).height;
    await heading.focus();
    assert((await heading.boundingBox()).height > collapsedHeight);
    await page.keyboard.press('Control+s');
    await page.waitForFunction(async ({ id, expected }) => {
      const { document } = await (await fetch(`/api/documents/${id}`)).json();
      return document.spec.pages[0].blocks.find((item) => item.id === 'p0-b002').text === expected;
    }, { id: documentId, expected: longText });
    await page.reload();
    await heading.waitFor();
    assert.equal(await heading.inputValue(), longText);
    assert.deepEqual(errors, []);
    console.log('Editor layout regression passed.');
  } finally {
    if (browser) await browser.close();
    if (server?.pid && server.exitCode === null && server.signalCode === null) {
      server.kill();
      await new Promise((resolve) => server.once('exit', resolve));
    }
    fs.rmSync(data, { recursive: true, force: true });
  }
}

run().catch((error) => { console.error(error); process.exitCode = 1; });
