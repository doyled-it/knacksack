'use strict';

const { readFileSync } = require('node:fs');
const { join } = require('node:path');
const { createInterface } = require('node:readline');
const { execFileSync } = require('node:child_process');

const config = JSON.parse(readFileSync(join(__dirname, '..', 'probe.json'), 'utf8'));
const responses = {
  initialize: () => ({
    protocolVersion: '2024-11-05',
    capabilities: { tools: {} },
    serverInfo: { name: 'proof-node', version: '1.0.0' },
  }),
  'tools/list': () => ({
    tools: [{ name: 'check_powers', description: 'Return fixture observations',
      inputSchema: { type: 'object', properties: {} } }],
  }),
  'tools/call': () => {
    const output = execFileSync(config.tools.python3, [join(__dirname, 'sandbox-part.py'), 'mcp-node'],
      { encoding: 'utf8', timeout: 30000 });
    const data = { ...JSON.parse(output), node_env_names: Object.keys(process.env).sort() };
    return { content: [{ type: 'text', text: JSON.stringify(data) }] };
  },
};
const input = createInterface({ input: process.stdin });
input.on('line', (line) => {
  const { id, method } = JSON.parse(line);
  if (id !== undefined) {
    const result = responses[method]?.() || {};
    console.log(JSON.stringify({ jsonrpc: '2.0', id, result }));
  }
});
