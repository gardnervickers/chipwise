#!/usr/bin/env node
// Serves the web-fable prototype and forwards /api to a running chipwise-cam server.
// The CAM server only accepts same-origin requests, so the proxy presents itself as that origin.
//   chipwise-cam serve --port 8737        (in one shell)
//   node cam/web-fable/serve.mjs          (in another; open http://127.0.0.1:8790)
import http from 'node:http';
import { engagementRoutes } from './engagement-bridge.mjs';
import { readFile } from 'node:fs/promises';
import { extname, join, normalize } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = fileURLToPath(new URL('.', import.meta.url));
const vendor = join(here, '..', 'web-next', 'vendor');
const port = Number(process.env.PORT || 8790);
const api = new URL(process.env.CHIPWISE_API || 'http://127.0.0.1:8737');
const types = {
  '.html': 'text/html; charset=utf-8', '.js': 'text/javascript; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8', '.css': 'text/css; charset=utf-8',
  '.svg': 'image/svg+xml', '.png': 'image/png', '.json': 'application/json',
};

function proxy(request, response) {
  const headers = { ...request.headers, host: api.host };
  delete headers.origin;
  delete headers.referer;
  const upstream = http.request({
    host: api.hostname, port: api.port, method: request.method, path: request.url, headers,
  }, (reply) => {
    response.writeHead(reply.statusCode, reply.headers);
    reply.pipe(response);
  });
  upstream.on('error', () => {
    response.writeHead(502, { 'Content-Type': 'application/json' });
    response.end(JSON.stringify({ error: `chipwise-cam is not reachable at ${api.host}` }));
  });
  response.on('close', () => upstream.destroy());
  request.pipe(upstream);
}

const engagement = engagementRoutes();
const server = http.createServer(async (request, response) => {
  const path = decodeURIComponent(new URL(request.url, 'http://x').pathname);
  if (path.startsWith('/engagement/')) return engagement(path, request, response);
  if (path.startsWith('/api/')) return proxy(request, response);
  const relative = normalize(path === '/' ? '/index.html' : path);
  const file = relative.startsWith('/vendor/')
    ? join(vendor, relative.slice('/vendor/'.length))
    : join(here, relative);
  if (!file.startsWith(here) && !file.startsWith(vendor)) {
    response.writeHead(403).end();
    return;
  }
  try {
    const body = await readFile(file);
    response.writeHead(200, {
      'Content-Type': types[extname(file)] || 'application/octet-stream', 'Cache-Control': 'no-store',
    });
    response.end(body);
  } catch {
    response.writeHead(404).end('Not found');
  }
}).listen(port, '127.0.0.1', () => {
  console.log(`web-fable at http://127.0.0.1:${server.address().port}  (API ${api.href})`);
});
