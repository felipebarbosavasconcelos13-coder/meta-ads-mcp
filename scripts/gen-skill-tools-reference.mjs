#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-only
//
// Generate skills/meta-ads-mcp/references/tools.md from a tools/list dump.
//
// Usage:
//   node scripts/gen-skill-tools-reference.mjs <tools.json> [--repo <repo-root>] [--out <file>]
//
// <tools.json> is a JSON array of MCP tools (name, description, annotations,
// inputSchema), or an object with a `tools` array (a raw tools/list result).
// Capture it from the running binary with any MCP client.
//
// Toolset grouping: Node cannot evaluate the Rust code, so the script parses
// the `toolset_of` match in src/toolsets.rs with a regex: every
// `"tool_name" | "other" => Variant,` arm maps those names to the group
// `Variant`. The `official` group is `crate::official_bridge::is_allowlisted`,
// so its members come from READ_ALLOWLIST and WRITE_ALLOWLIST in
// src/official_bridge.rs. The script warns (stderr) about tools present in the
// dump but absent from toolsets.rs, and the reverse.
//
// Markers come from the annotations: readOnlyHint=true -> [leitura];
// otherwise destructiveHint=true -> [destrutiva]; otherwise [escrita].
// The required parameters are the top-level `required` of the input schema;
// when a required parameter is a oneOf of objects told apart by a `const`
// property (for example `content.kind`), the accepted values are listed too.

import { readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const args = process.argv.slice(2);
let toolsPath;
let repo = resolve(dirname(fileURLToPath(import.meta.url)), '..');
let out;
for (let i = 0; i < args.length; i += 1) {
  if (args[i] === '--repo') repo = resolve(args[++i]);
  else if (args[i] === '--out') out = resolve(args[++i]);
  else if (!toolsPath) toolsPath = resolve(args[i]);
  else fail(`unexpected argument: ${args[i]}`);
}
if (!toolsPath) fail('usage: gen-skill-tools-reference.mjs <tools.json> [--repo <root>] [--out <file>]');
out ??= join(repo, 'skills', 'meta-ads-mcp', 'references', 'tools.md');

function fail(message) {
  console.error(message);
  process.exit(1);
}

// ---- inputs ---------------------------------------------------------------

const raw = JSON.parse(readFileSync(toolsPath, 'utf8'));
const tools = Array.isArray(raw) ? raw : raw.tools ?? raw.result?.tools;
if (!Array.isArray(tools)) fail('tools.json must be an array of tools or a tools/list result');

const toolsetsRs = readFileSync(join(repo, 'src', 'toolsets.rs'), 'utf8');
const bridgeRs = readFileSync(join(repo, 'src', 'official_bridge.rs'), 'utf8');

function parseToolsets(source) {
  const start = source.indexOf('fn toolset_of');
  if (start < 0) fail('toolset_of not found in src/toolsets.rs');
  const end = source.indexOf('_ => return None', start);
  const body = source.slice(start, end);
  const map = new Map();
  const arm = /((?:"[a-z0-9_]+"\s*\|?\s*)+)=>\s*([A-Z][A-Za-z]+)\s*,/g;
  for (const match of body.matchAll(arm)) {
    const group = match[2].toLowerCase();
    for (const name of match[1].matchAll(/"([a-z0-9_]+)"/g)) map.set(name[1], group);
  }
  return map;
}

function parseConstList(source, constName) {
  const match = source.match(new RegExp(`const ${constName}: \\[&str; \\d+\\] = \\[([^\\]]*)\\]`));
  if (!match) fail(`${constName} not found in src/official_bridge.rs`);
  return [...match[1].matchAll(/"([a-z0-9_]+)"/g)].map((m) => m[1]);
}

const groupOf = parseToolsets(toolsetsRs);
const officialReads = parseConstList(bridgeRs, 'READ_ALLOWLIST');
const officialWrites = parseConstList(bridgeRs, 'WRITE_ALLOWLIST');
const officialDestructive = new Set(parseConstList(bridgeRs, 'DESTRUCTIVE_WRITES'));
for (const name of [...officialReads, ...officialWrites]) groupOf.set(name, 'official');

// ---- helpers --------------------------------------------------------------

const GROUP_ORDER = [
  'core', 'insights', 'audiences', 'catalogs', 'measurement',
  'leads', 'business', 'automation', 'planning', 'official',
];

const GROUP_NOTES = {
  core: 'Sempre ligado. Contas, campanhas, conjuntos, anúncios, criativos, mídia, Páginas, segmentação, comentários, extensões, rótulos, cronogramas de orçamento, planos de mutação, opportunity score e problemas de entrega.',
  insights: 'Insights, jobs assíncronos de relatório, relatórios, métricas derivadas e tendência de desempenho.',
  audiences: 'Públicos personalizados, semelhantes, de engajamento e de site.',
  catalogs: 'Catálogos, produtos, feeds, lotes de itens e sinais de marketplace.',
  measurement: 'Conversions API, datasets e conversões personalizadas.',
  leads: 'Formulários instantâneos, leads, leads de teste e webhooks de lead.',
  business: 'Ativos do Business, permissões de parceria, Threads e contas do IG ligadas à Página.',
  automation: 'Regras, estudos A/B e regras de valor.',
  planning: 'Previsões de alcance e frequência e busca na Biblioteca de Anúncios.',
  official: 'Ponte para o MCP oficial da Meta (`https://mcp.facebook.com/ads`). Leituras ligadas por padrão; escritas só com `META_ADS_OFFICIAL_WRITES=on`.',
};

function marker(tool) {
  const a = tool.annotations ?? {};
  if (a.readOnlyHint === true) return '[leitura]';
  if (a.destructiveHint === true) return '[destrutiva]';
  return '[escrita]';
}

function firstSentence(text) {
  const clean = String(text ?? '').replace(/\s+/g, ' ').trim();
  const match = clean.match(/^(.+?[.!?])(\s|$)/);
  let sentence = match ? match[1] : clean;
  if (sentence.length > 220) sentence = `${sentence.slice(0, 217).trimEnd()}...`;
  return sentence.replace(/\|/g, '\\|');
}

function resolveRef(schema, root) {
  let current = schema;
  for (let guard = 0; current && current.$ref && guard < 10; guard += 1) {
    const path = current.$ref.replace(/^#\//, '').split('/');
    current = path.reduce((node, key) => node?.[key], root);
  }
  return current;
}

// For a oneOf/anyOf of objects with a shared `const` discriminator, return
// "key: a|b|c".
function discriminator(schema, root) {
  const node = resolveRef(schema, root);
  const variants = node?.oneOf ?? node?.anyOf;
  if (!Array.isArray(variants) || variants.length < 2) return null;
  const resolved = variants.map((v) => resolveRef(v, root));
  const candidateKeys = Object.keys(resolved[0]?.properties ?? {});
  for (const key of candidateKeys) {
    const values = resolved.map((v) => {
      const prop = resolveRef(v?.properties?.[key], root);
      return prop?.const ?? (Array.isArray(prop?.enum) && prop.enum.length === 1 ? prop.enum[0] : undefined);
    });
    if (values.every((v) => typeof v === 'string')) return `${key}: ${values.join('\\|')}`;
  }
  return null;
}

function requiredParams(tool) {
  const schema = tool.inputSchema ?? {};
  const required = Array.isArray(schema.required) ? schema.required : [];
  if (required.length === 0) return '—';
  return required
    .map((name) => {
      const kinds = discriminator(schema.properties?.[name], schema);
      return kinds ? `\`${name}\` (${kinds})` : `\`${name}\``;
    })
    .join(', ');
}

// ---- build ----------------------------------------------------------------

const byGroup = new Map(GROUP_ORDER.map((g) => [g, []]));
const unmapped = [];
for (const tool of tools) {
  const group = groupOf.get(tool.name);
  if (!group) {
    unmapped.push(tool);
    continue;
  }
  if (!byGroup.has(group)) byGroup.set(group, []);
  byGroup.get(group).push(tool);
}
const listed = new Set(tools.map((t) => t.name));
const missingFromDump = [...groupOf.keys()].filter(
  (name) => !listed.has(name) && !officialWrites.includes(name),
);
for (const tool of unmapped) console.error(`warning: ${tool.name} is not mapped in src/toolsets.rs`);
for (const name of missingFromDump) console.error(`warning: ${name} is mapped but absent from ${toolsPath}`);

const local = tools.filter((t) => groupOf.get(t.name) !== 'official').length;
const official = tools.length - local;
const counts = { '[leitura]': 0, '[escrita]': 0, '[destrutiva]': 0 };
for (const tool of tools) counts[marker(tool)] += 1;

const lines = [];
lines.push('# Referência de tools do armavita-meta-ads-mcp');
lines.push('');
lines.push('<!-- Gerado por scripts/gen-skill-tools-reference.mjs a partir de um dump de tools/list. Não edite à mão: rode o script de novo. -->');
lines.push('');
lines.push(`Total listado: **${tools.length}** (${local} locais + ${official} da ponte oficial). `
  + `Leitura: ${counts['[leitura]']}, escrita: ${counts['[escrita]']}, destrutiva: ${counts['[destrutiva]']}.`);
lines.push('');
lines.push('- `[leitura]`: `readOnlyHint=true`. `[escrita]`: muda estado, `destructiveHint=false`. '
  + '`[destrutiva]`: `destructiveHint=true` (altera ou remove estado existente).');
lines.push('- "Obrigatórios" é o `required` do `inputSchema`; quando um parâmetro tem variantes, '
  + 'o valor do discriminador aparece entre parênteses. Os demais campos e limites estão no schema da tool.');
lines.push('- Grupo = valor de `META_ADS_TOOLSETS`. `core` está sempre ligado.');
lines.push('');
lines.push('| Grupo | Tools |');
lines.push('| --- | ---: |');
for (const group of byGroup.keys()) lines.push(`| \`${group}\` | ${byGroup.get(group).length} |`);
if (unmapped.length) lines.push(`| (sem grupo) | ${unmapped.length} |`);
lines.push('');

for (const [group, list] of byGroup) {
  lines.push(`## \`${group}\` (${list.length})`);
  lines.push('');
  if (GROUP_NOTES[group]) {
    lines.push(GROUP_NOTES[group]);
    lines.push('');
  }
  if (list.length) {
    lines.push('| Tool | Tipo | O que faz | Obrigatórios |');
    lines.push('| --- | --- | --- | --- |');
    for (const tool of [...list].sort((a, b) => a.name.localeCompare(b.name))) {
      lines.push(`| \`${tool.name}\` | ${marker(tool)} | ${firstSentence(tool.description)} | ${requiredParams(tool)} |`);
    }
    lines.push('');
  }
  if (group === 'official') {
    const absent = officialWrites.filter((name) => !listed.has(name));
    if (absent.length) {
      lines.push(`Escritas oficiais fora desta listagem (aparecem só com \`META_ADS_OFFICIAL_WRITES=on\`; `
        + 'exigem `apply_acknowledgement=APPLY_LIVE_META_ADS_CHANGES`, e as exclusões também '
        + '`removal_acknowledgement=CONFIRM_META_ADS_REMOVALS`):');
      lines.push('');
      for (const name of absent) {
        lines.push(`- \`${name}\` ${officialDestructive.has(name) ? '[destrutiva]' : '[escrita]'}`);
      }
      lines.push('');
    }
  }
}

if (unmapped.length) {
  lines.push('## Sem grupo');
  lines.push('');
  for (const tool of unmapped) lines.push(`- \`${tool.name}\` ${marker(tool)}: ${firstSentence(tool.description)}`);
  lines.push('');
}

mkdirSync(dirname(out), { recursive: true });
writeFileSync(out, `${lines.join('\n').trimEnd()}\n`);
console.error(`wrote ${out}: ${tools.length} tools`);
