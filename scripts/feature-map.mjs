#!/usr/bin/env node
// Generates the README's feature map: every MCP tool and 2FA method, and how
// it has been checked.
//
//   node scripts/feature-map.mjs           writes .github/media/features.svg
//   node scripts/feature-map.mjs --check   fails when that file is out of date
//
// The tools are read from the server's source (every `#[tool(...)]` function
// in crates/wh-mcp/src), one row per source file. How each one has been
// checked is set by hand in CHECKED below; the script fails when a tool has
// no entry there, or an entry names a tool that no longer exists. The output
// is a pure function of the source and this file, so it is the same on
// every machine. The layout follows the coverage maps of
// resend/n8n-nodes-resend.
import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = fileURLToPath(new URL('..', import.meta.url));
const TOOLS_DIR = join(ROOT, 'crates', 'wh-mcp', 'src');
const OUT = join(ROOT, '.github', 'media', 'features.svg');

const LEGEND = {
  live: 'checked on a real account',
  mock: 'mock server only',
  unsupported: 'not supported',
  notPlanned: 'not planned',
};

// Rows, in order: the tool files, then rows that are not tools.
const TOOL_FILES = {
  'server.rs': 'Session',
  'ans_tools.rs': 'Ans',
  'bs_tools.rs': 'Brightspace',
  'mijn_tools.rs': 'mijn.windesheim',
  'core_tools.rs': 'Across sources',
};

// How each tool has been checked. Writing to Ans and Brightspace has never
// been run against the real sites (see the README).
const CHECKED = {
  login: 'live',
  login_wait: 'live',
  login_code: 'mock',
  status: 'live',
  logout: 'live',
  ans_courses: 'live',
  ans_assignments: 'live',
  ans_result: 'live',
  ans_download: 'live',
  ans_upload: 'mock',
  ans_submit: 'mock',
  bs_courses: 'live',
  bs_content: 'live',
  bs_assignments: 'live',
  bs_grades: 'live',
  bs_announcements: 'live',
  bs_calendar: 'live',
  bs_download: 'live',
  bs_submit: 'mock',
  schedule: 'live',
  study_progress: 'live',
  official_results: 'live',
  mijn_news: 'live',
  deadlines: 'live',
  whats_new: 'live',
  search: 'live',
};

// Items that are not tools, added after the tools of the row they belong to.
const EXTRA = {
  Brightspace: [{ label: 'Group dropbox folders', status: 'unsupported' }],
};
const EXTRA_ROWS = [
  {
    name: '2FA methods',
    items: [
      { label: 'Microsoft Authenticator, number matching', status: 'live' },
      { label: 'Microsoft Authenticator, approval', status: 'mock' },
      { label: 'Authenticator app code', status: 'mock' },
      { label: 'Hardware token code', status: 'mock' },
      { label: 'Text message', status: 'mock' },
      { label: 'Phone call', status: 'mock' },
      { label: 'Microsoft (Entra) 2FA page', status: 'mock' },
      { label: 'FIDO2 security key', status: 'unsupported' },
      { label: 'SURFsecureID (employees)', status: 'unsupported' },
    ],
  },
  {
    name: 'Outlook, Teams',
    items: [
      { label: 'Outlook mail', status: 'notPlanned' },
      { label: 'Teams', status: 'notPlanned' },
    ],
  },
];

const SIZE = 13;
const GAP = 3;
const PITCH = SIZE + GAP;
const SQUARES_WIDTH = 400;
const PER_LINE = Math.floor((SQUARES_WIDTH + GAP) / PITCH);
const PAD = 20;
const NAME_WIDTH = 150;
const COUNT_WIDTH = 80;
const WIDTH = PAD + NAME_WIDTH + SQUARES_WIDTH + COUNT_WIDTH + PAD;
const ROW_GAP = 12;
const TITLE_BASELINE = 30;
const ROWS_TOP = 54;

const STYLE = `
    .bg { fill: #ffffff; }
    .t { fill: #1f2328; font: 600 16px -apple-system, "Segoe UI", Helvetica, Arial, sans-serif; }
    .n { fill: #1f2328; font: 13px -apple-system, "Segoe UI", Helvetica, Arial, sans-serif; }
    .c { fill: #59636e; font: 12px -apple-system, "Segoe UI", Helvetica, Arial, sans-serif; }
    .s-live { fill: #1a7f37; }
    .s-mock { fill: #9a6700; }
    .s-unsupported { fill: #8c959f; }
    .s-notPlanned { fill: #d0d7de; }
    @media (prefers-color-scheme: dark) {
      .bg { fill: #0d1117; }
      .t, .n { fill: #e6edf3; }
      .c { fill: #8b949e; }
      .s-live { fill: #2ea043; }
      .s-mock { fill: #d29922; }
      .s-unsupported { fill: #6e7681; }
      .s-notPlanned { fill: #30363d; }
    }
  `;

const escapeXml = (text) =>
  String(text)
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');

/** The `live/total` of some items. Items that are not planned do not count. */
function countItems(items) {
  const counted = items.filter((i) => i.status !== 'notPlanned');
  return {
    ok: counted.filter((i) => i.status === 'live').length,
    total: counted.length,
  };
}

/** The tool functions in one source file, in source order. */
function toolsIn(file) {
  const src = readFileSync(join(TOOLS_DIR, file), 'utf8');
  const re = /#\[tool\([\s\S]*?\)\]\s*(?:pub(?:\([^)]*\))?\s+)?async fn (\w+)/g;
  return [...src.matchAll(re)].map((m) => m[1]);
}

/** The rows: one per tool file, then the extra rows. */
export function rows() {
  const found = new Set();
  const out = [];
  for (const [file, name] of Object.entries(TOOL_FILES)) {
    const items = toolsIn(file).map((tool) => {
      found.add(tool);
      const status = CHECKED[tool];
      if (!status) throw new Error(`${tool} (${file}) has no entry in CHECKED`);
      return { label: tool, status, tool: true };
    });
    out.push({ name, items: [...items, ...(EXTRA[name] ?? [])] });
  }
  const others = readdirSync(TOOLS_DIR).filter(
    (f) => f.endsWith('.rs') && !(f in TOOL_FILES) && toolsIn(f).length,
  );
  if (others.length) throw new Error(`tools in a file with no row: ${others.join(', ')}`);
  const stale = Object.keys(CHECKED).filter((tool) => !found.has(tool));
  if (stale.length) throw new Error(`CHECKED names tools that do not exist: ${stale.join(', ')}`);
  return [...out, ...EXTRA_ROWS];
}

/**
 * The SVG: a title line, one row per group (name at the left, a square per
 * item, `live/total` right-aligned), then the legend.
 */
export function render(rows) {
  const tools = countItems(rows.flatMap((r) => r.items.filter((i) => i.tool)));
  const pct = Math.round((tools.ok / tools.total) * 100);
  const title = `Tools checked on a real account: ${pct}% (${tools.ok}/${tools.total})`;
  const parts = [];
  let y = ROWS_TOP;
  for (const row of rows) {
    const lines = Math.max(1, Math.ceil(row.items.length / PER_LINE));
    const { ok, total } = countItems(row.items);
    const countText = total === 0 ? 'not planned' : `${ok}/${total}`;
    parts.push(
      `  <text class="n" x="${PAD}" y="${y + SIZE - 2}">${escapeXml(row.name)}</text>`,
      `  <text class="c" x="${WIDTH - PAD}" y="${y + SIZE - 2}" text-anchor="end">${countText}</text>`,
    );
    row.items.forEach((item, i) => {
      const x = PAD + NAME_WIDTH + (i % PER_LINE) * PITCH;
      const ry = y + Math.floor(i / PER_LINE) * PITCH;
      const tip = `${item.label}: ${LEGEND[item.status]}`;
      parts.push(
        `  <rect class="s-${item.status}" x="${x}" y="${ry}" width="${SIZE}" height="${SIZE}" rx="3"><title>${escapeXml(tip)}</title></rect>`,
      );
    });
    y += lines * PITCH - GAP + ROW_GAP;
  }
  const legendY = y + 8;
  let lx = PAD;
  for (const [status, label] of Object.entries(LEGEND)) {
    parts.push(
      `  <rect class="s-${status}" x="${lx}" y="${legendY}" width="${SIZE}" height="${SIZE}" rx="3"/>`,
      `  <text class="c" x="${lx + SIZE + 6}" y="${legendY + SIZE - 2}">${escapeXml(label)}</text>`,
    );
    lx += SIZE + 6 + label.length * 7 + 16;
  }
  const height = legendY + SIZE + PAD;
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${WIDTH}" height="${height}" viewBox="0 0 ${WIDTH} ${height}" role="img" aria-label="${escapeXml(title)}">
  <title>${escapeXml(title)}</title>
  <style>${STYLE}</style>
  <rect class="bg" width="${WIDTH}" height="${height}" rx="6"/>
  <text class="t" x="${PAD}" y="${TITLE_BASELINE}" aria-hidden="true">${escapeXml(title)}</text>
${parts.join('\n')}
</svg>
`;
}

const svg = render(rows());
if (process.argv.includes('--check')) {
  let current = '';
  try {
    current = readFileSync(OUT, 'utf8');
  } catch {}
  if (current !== svg) {
    console.error('.github/media/features.svg is out of date: run `node scripts/feature-map.mjs`');
    process.exit(1);
  }
  console.log('features.svg is up to date');
} else {
  writeFileSync(OUT, svg);
  console.log(`wrote ${OUT}`);
}
