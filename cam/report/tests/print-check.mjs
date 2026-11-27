import assert from 'node:assert/strict';
import { mkdir, readdir, readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { dirname, join, relative, resolve } from 'node:path';

const [directory, pdfDirectory, ...extra] = process.argv.slice(2);
if (!directory || extra.length) {
  console.error('Usage: node cam/report/tests/print-check.mjs DIR [PDF_DIR]');
  process.exit(2);
}

const reports = (await readdir(directory, { recursive: true, withFileTypes: true }))
  .filter(entry => entry.isFile() && /(?:^|-)setup-sheet\.html$/.test(entry.name))
  .map(entry => resolve(entry.parentPath, entry.name))
  .sort();
assert(reports.length, `No setup-sheet HTML files in ${directory}`);

// createRequire also supports NODE_PATH when Playwright is installed outside the repo.
const { chromium } = createRequire(import.meta.url)('playwright');
const papers = [
  { format: 'Letter', widthMm: 215.9, heightMm: 279.4 },
  { format: 'A4', widthMm: 210, heightMm: 297 },
];
const pxPerMm = 96 / 25.4;
const browser = await chromium.launch({
  executablePath: process.env.CHIPWISE_CHROMIUM_EXECUTABLE,
  args: process.env.CHIPWISE_CHROMIUM_SINGLE_PROCESS === '1'
    ? ['--single-process', '--no-zygote']
    : [],
});

try {
  // Single-process Chromium cannot open multiple browser contexts.
  const page = await browser.newPage();
  await page.emulateMedia({ media: 'print' });
  for (const report of reports) {
    const html = await readFile(report, 'utf8');
    const relativeName = relative(directory, report);
    for (const { format, widthMm, heightMm } of papers) {
      // Use the content area after the 12 mm top/side and 14 mm bottom margins.
      const width = Math.floor((widthMm - 24) * pxPerMm);
      const height = Math.floor((heightMm - 26) * pxPerMm);
      const label = `${relativeName} (${format})`;
      await page.setViewportSize({ width, height });
      await page.setContent(html);
      const { overview, setups, overflow } = await page.evaluate(async pageWidth => {
        await document.fonts.ready;
        const overflow = [];
        const beyond = rect => rect.width > 0 && (rect.left < -1 || rect.right > pageWidth + 1);
        for (const element of document.querySelectorAll('main, main *')) {
          if (!beyond(element.getBoundingClientRect())) continue;
          overflow.push(element.tagName + (element.id ? '#' + element.id : ''));
        }
        const text = document.createTreeWalker(document.querySelector('main') ?? document.body,
          NodeFilter.SHOW_TEXT);
        const range = document.createRange();
        while (text.nextNode()) {
          const node = text.currentNode;
          if (!node.textContent.trim()) continue;
          range.selectNodeContents(node);
          if ([...range.getClientRects()].some(beyond)) {
            overflow.push(JSON.stringify(node.textContent.trim().slice(0, 80)));
          }
        }
        return {
          overview: document.querySelectorAll('main > article#overview.page').length,
          setups: document.querySelectorAll('main > article.page[id^="setup-"]').length,
          overflow,
        };
      }, width);
      const path = pdfDirectory && join(pdfDirectory, relativeName.replace(/\.html$/, `-${format}.pdf`));
      if (path) await mkdir(dirname(path), { recursive: true });
      const pdf = await page.pdf({ path, format, printBackground: true, preferCSSPageSize: true });
      // Chromium/Skia publishes each page as an uncompressed page dictionary.
      const rawPdf = pdf.toString('latin1');
      const pages = [...rawPdf.matchAll(/^\d+ \d+ obj\s*<<\s*\/Type\s*\/Page\b/gm)].length;
      assert.equal(overview, 1, `${label} must contain one overview`);
      assert.equal(pages, 1 + setups, `${label} print page count`);
      const mediaBoxes = [...rawPdf.matchAll(/^\/MediaBox\s*\[0 0 ([\d.]+) ([\d.]+)\]/gm)];
      assert.equal(mediaBoxes.length, pages, `${label} PDF media boxes`);
      for (const [, widthPt, heightPt] of mediaBoxes) {
        // Allow Chromium's rounding to physical print device units.
        assert(Math.abs(widthPt - widthMm * 72 / 25.4) < 1.5 &&
          Math.abs(heightPt - heightMm * 72 / 25.4) < 1.5, `${label} PDF paper size`);
      }
      assert.deepEqual(overflow, [], `${label} elements outside the print width`);
      console.log(`${label}: ${pages} pages; fits the print width`);
    }
  }
} finally {
  await browser.close();
}
