#!/usr/bin/env node
/**
 * The API's documentation as the TypeScript serves it, for src/api_docs to serve the same,
 * byte for byte.
 *
 *   mise exec node@22 -- node tools/golden/api_docs.cjs
 *
 * Writes, under tests/golden/api_docs/:
 *   documents.json  the version, the guide's text, and `JSON.stringify(openapiSpec)`
 *                   (the body of GET /openapi.json)
 *   swagger.json    the page of GET /docs/ and its script /docs/swagger-ui-init.js, as
 *                   swagger-ui-express makes them with the options of src/index.ts
 *
 * Nothing is served and nothing reaches the network.
 */
const fs = require('fs');
const path = require('path');

const ORACLE = require('../e2e/lib/common.cjs').oraclePath();
const { API_VERSION, integrationGuide } = require(path.join(ORACLE, 'dist/apiDocs/guide.js'));
const { openapiSpec } = require(path.join(ORACLE, 'dist/apiDocs/openapi.js'));

const out = path.join(__dirname, '../../tests/golden/api_docs');
fs.mkdirSync(out, { recursive: true });
fs.writeFileSync(path.join(out, 'documents.json'), JSON.stringify([
  { input: 'API_VERSION', output: API_VERSION },
  { input: 'integrationGuide', output: integrationGuide },
  { input: 'openapiSpec', output: JSON.stringify(openapiSpec) },
], null, 1) + '\n');

// The page and its script, with the options index.ts gives swagger-ui-express
const swaggerUi = require(path.join(ORACLE, 'node_modules/swagger-ui-express'));
const html = swaggerUi.generateHTML(openapiSpec, {
  customSiteTitle: 'Fragrance API',
  customCss: '.swagger-ui .topbar { display: none }',
  swaggerOptions: { persistAuthorization: true, tryItOutEnabled: true },
});
let init = null;
swaggerUi.serve[0]({ url: '/swagger-ui-init.js' }, { set() {}, send(body) { init = body; } }, () => {});
fs.writeFileSync(path.join(out, 'swagger.json'), JSON.stringify([
  { input: 'page', output: html },
  { input: 'swagger-ui-init.js', output: init },
], null, 1) + '\n');
console.log('written');
