import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
const require = createRequire(new URL('../../../lab/package.json', import.meta.url));

// Load actual viewport modules in an isolated WebGL page. No server or part required.
export async function render(files, inspect) {
  const { chromium } = require('playwright');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--enable-unsafe-swiftshader', '--use-angle=swiftshader']});
  try {
    const page = await browser.newPage();
    const modules = new Map();
    for (const path of [...files, 'vendor/three.module.min.js']) {
      modules.set('/'+path, await readFile(new URL('../../'+path, import.meta.url)));
    }
    await page.route('**/*', (route) => {
      const path = new URL(route.request().url()).pathname;
      if (path === '/') return route.fulfill({contentType:'text/html', body:
        '<script type="importmap">{"imports":{"three":"/vendor/three.module.min.js"}}</script>'});
      return route.fulfill({contentType:'text/javascript', body:modules.get(path)});
    });
    await page.goto('http://workbench.test/');
    return await page.evaluate(inspect);
  } finally { await browser.close(); }
}
