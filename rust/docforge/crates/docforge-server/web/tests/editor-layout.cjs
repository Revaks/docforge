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

function fixture(sourcePath) {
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
  blocks[0].ocr_words = [
    { text: 'Синтетический', confidence: 45, bbox: bounds(.36, .12, .55, .137) },
    { text: 'автор', confidence: 95, bbox: bounds(.57, .12, .65, .137) },
  ];
  const cells = [
    { row: 0, column: 0, row_span: 1, column_span: 1, text: 'Item' },
    { row: 0, column: 1, row_span: 1, column_span: 1, text: 'Amount' },
    { row: 1, column: 0, row_span: 1, column_span: 1, text: 'Long description\nSecond line' },
    { row: 1, column: 1, row_span: 1, column_span: 1, text: '123.45' },
  ];
  cells[1].ocr_words = [{ text: 'Amount', confidence: 61, bbox: bounds(.58, .11, .71, .15) }];
  const image = { path: sourcePath, width: 16, height: 16 };
  const table = block('p1-b000', 'table', 'Item\tAmount\nLong description Second line\t123.45', bounds(.10, .10, .85, .24));
  table.table = { columns: [.1, .55, .85], rows: [.1, .155, .24], cells, borderless: true };
  return {
    id: documentId, name: 'editor-layout.pdf', title: 'Editor layout regression', kind: 'pdf', language: 'ru,en',
    createdAt: 1, updatedAt: 1, pageCount: 2, blockCount: blocks.length + 1, sourceUploadId: null,
    spec: {
      version: 1, title: 'Editor layout regression', author: '', language: 'ru,en',
      meta: { source_path: null, created_at: null, page_count: 2 },
      pages: [
        { index: 0, width_pt: 405.35, height_pt: 575.43, blocks, image },
        { index: 1, width_pt: 405.35, height_pt: 575.43, blocks: [table], image },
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
    const sourcePath = path.join(data, 'source.png');
    fs.writeFileSync(sourcePath, Buffer.from('iVBORw0KGgoAAAANSUhEUgAAABAAAAAQCAIAAACQkWg2AAAAGUlEQVR4nGP8//8/AymAiSTVoxpGNQwpDQBVbQMdPVIhQwAAAABJRU5ErkJggg==', 'base64'));
    const document = fixture(sourcePath);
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
    assert.equal(await page.locator('.ac-ocr-suspect').count(), 1);
    await page.locator('#toggle-split').click();
    assert.equal(await page.locator('.ac-reference-sheet .ac-source').count(), 1);
    await page.waitForFunction(() => document.querySelector('.ac-reference-sheet img')?.naturalWidth > 0);
    assert.equal(await page.locator('.ac-ocr-word').count(), 1);
    await page.locator('#editor-zoom-fit').click();
    assert.equal(await page.locator('.ac-sheet').count(), 1);
    await page.locator('.ac-ocr-word').click();
    assert.equal(await page.locator('[data-block-id="p0-b000"]').evaluate((field) => field.value.slice(field.selectionStart, field.selectionEnd)), 'Синтетический');
    await page.locator('#toggle-ocr-review').click();
    assert.equal(await page.locator('.ac-ocr-word, .ac-ocr-suspect').count(), 0);
    await page.locator('#toggle-ocr-review').click();
    await page.locator('#editor-next-page').click();
    await page.locator('.ac-ocr-word').click();
    assert.equal(await page.locator('[data-cell-index="1"]').evaluate((field) => field.value.slice(field.selectionStart, field.selectionEnd)), 'Amount');
    await page.locator('#editor-prev-page').click();
    await page.locator('#toggle-split').click();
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

    const readDocument = async () => (await (await context.request.get(`/api/documents/${documentId}`)).json()).document;
    await heading.focus();
    await page.locator('#style-font').selectOption('arial');
    await page.locator('#style-size').fill('15');
    await page.locator('#style-color').fill('#235789');
    await page.locator('#style-apply').click();
    await page.waitForFunction(() => document.querySelector('[data-block-id="p0-b002"]')?.style.fontFamily.includes('Arial'));
    assert.equal((await readDocument()).spec.pages[0].blocks[2].style.size_pt, 15);

    await page.locator('#toggle-find').click();
    await page.locator('#editor-find-query').fill('Edited heading');
    await page.locator('#find-next').click();
    assert.equal(await heading.evaluate((field) => field.value.slice(field.selectionStart, field.selectionEnd)), 'Edited heading');
    await page.locator('#editor-replace-query').fill('Revised heading');
    await page.locator('#replace-all').click();
    assert((await heading.inputValue()).startsWith('Revised heading'));
    await page.locator('#find-close').click();

    await page.locator('#editor-perspective').click();
    const source = page.locator('.ac-source-perspective');
    await source.waitFor();
    const sourceSize = await source.boundingBox();
    for (const [x, y] of [[.1, .1],[.9, .1],[.9, .9],[.1, .9]]) {
      await source.click({ position: { x: sourceSize.width * x, y: sourceSize.height * y } });
    }
    assert.equal(await page.locator('.ac-perspective-point').count(), 4);
    assert(await page.locator('#perspective-apply').isEnabled());
    await page.locator('#perspective-close').click();

    await page.locator('#toggle-structure').click();
    const initialCount = initialText.length;
    await page.locator('#struct-add-text').click();
    await page.waitForFunction((count) => document.querySelectorAll('.ac-geometry-block').length === count, initialCount + 1);
    const inserted = await page.locator('.ac-geometry-block.selected').getAttribute('data-geometry-block');
    assert(inserted);
    await page.locator('#struct-x').fill('25');
    await page.locator('#struct-w').fill('50');
    await page.locator('#struct-bounds').click();
    await page.waitForFunction(() => Math.abs(parseFloat(document.querySelector('.ac-geometry-block.selected')?.style.left) - 25) < .1);
    assert.equal((await readDocument()).spec.pages[0].blocks.find((block) => block.id === inserted).bbox.x0, .25);
    await page.locator('#struct-delete-block').click();
    await page.waitForFunction((count) => document.querySelectorAll('.ac-geometry-block').length === count, initialCount);
    await page.locator('#undo-edit').click();
    await page.waitForFunction((count) => document.querySelectorAll('.ac-geometry-block').length === count, initialCount + 1);
    await page.locator('#redo-edit').click();
    await page.waitForFunction((count) => document.querySelectorAll('.ac-geometry-block').length === count, initialCount);

    await page.locator('#struct-add-table').click();
    await page.locator('#struct-rows').waitFor();
    await page.locator('#struct-rows').fill('4');
    await page.locator('#struct-table-size').click();
    await page.waitForFunction(() => document.querySelectorAll('.ac-cell').length === 12);
    await page.locator('#struct-merge').click();
    await page.waitForFunction(() => document.querySelectorAll('.ac-cell').length === 11);
    await page.locator('#struct-split').click();
    await page.waitForFunction(() => document.querySelectorAll('.ac-cell').length === 12);
    await page.locator('#struct-image-input').setInputFiles(sourcePath);
    await page.waitForFunction(() => document.querySelector('.ac-figure')?.naturalWidth > 0);
    const figure = (await readDocument()).spec.pages[0].blocks.find((block) => block.kind === 'figure');
    assert(figure.image.path.endsWith('.png'));
    await page.locator('#struct-page-forward').click();
    await page.waitForFunction(() => document.querySelector('#editor-page-input')?.value === '2');
    let changed = await readDocument();
    assert.equal(changed.spec.pages[1].source_page_index, 0);
    await page.locator('#struct-page-rotate').click();
    await page.waitForFunction(() => parseFloat(document.querySelector('.ac-sheet').style.width) > parseFloat(document.querySelector('.ac-sheet').style.height));
    changed = await readDocument();
    assert.equal(changed.spec.pages[1].rotation_quarters, 1);
    const stale = await context.request.post(`/api/documents/${documentId}/structure`, { headers: { Origin: address }, data: { action: 'rotatePage', page: 1, baseUpdatedAt: changed.updatedAt - 1 } });
    assert.equal(stale.status(), 409);

    const uploadScan = async (name) => {
      const response = await context.request.post('/api/uploads', { headers: { Origin: address }, multipart: {
        language: 'en', file: { name, mimeType: 'image/png', buffer: fs.readFileSync(sourcePath) },
      } });
      assert.equal(response.status(), 201);
      return (await response.json()).document.id;
    };
    const aId = await uploadScan('scan-a.png');
    const bId = await uploadScan('scan-b.png');
    const response = await context.request.post('/api/jobs', { headers: { Origin: address }, data: { kind: 'compare', aId, bId, pages: true } });
    assert.equal(response.status(), 202);
    const jobId = (await response.json()).job.id;
    let completedJob;
    for (let attempt = 0; attempt < 100; attempt++) {
      completedJob = (await (await context.request.get(`/api/jobs/${jobId}`)).json()).job;
      if (completedJob.status === 'done' || completedJob.status === 'failed') break;
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    assert.equal(completedJob?.status, 'done', JSON.stringify(completedJob));
    const result = completedJob.output;
    assert.equal(result.diff.summary.similarity_percent, null);
    assert.deepEqual(result.diff.entries, []);
    assert.equal(result.pages[0].similarity, 100);
    await page.goto('/#jobs');
    const job = page.locator(`[data-job-card="${jobId}"]`);
    await job.locator('.compare-result').waitFor();
    assert.match(await job.locator('.compare-result .notice').innerText(), /Unavailable|Недоступна/);
    assert.equal(await job.locator('.page-sim-row strong').innerText(), '100.0%');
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
