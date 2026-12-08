#!/usr/bin/env node
// Generates the README header: the Model Context Protocol and Windesheim
// logos side by side, in two versions.
//
//   cd scripts && pnpm install && pnpm readme:header
//
// .github/media/header-light.png  dark logos, for light pages
// .github/media/header-dark.png   light logos, for GitHub's dark theme
//
// Each version is laid out as an SVG, then rendered to PNG with resvg, so
// every Markdown viewer shows the same image. The layout follows the lockup
// of n8n's logo rules (https://guidelines.n8n.design/logo), as the README
// header of resend/n8n-nodes-resend does:
// - the MCP logo comes first, then a plus, then the Windesheim logo;
// - the plus is half as tall as the MCP logo, with a gap of 4/7 of that
//   height on either side;
// - the lockup keeps clear space as tall as the MCP logo on every side. That
//   space is part of the image, so nothing on the page can crowd it.
//
// The logos come from unchanged copies of the official files, kept in
// .github/media/brand:
//   mcp-logo-black.svg   https://github.com/modelcontextprotocol/modelcontextprotocol/blob/main/docs/logo/light.svg
//   mcp-logo-white.svg   https://github.com/modelcontextprotocol/modelcontextprotocol/blob/main/docs/logo/dark.svg
//   windesheim-logo.svg  the header logo of https://www.windesheim.nl
//                        (Windesheim_logo_def_online.svg)
// Windesheim publishes no white version, so the dark header recolours the
// logo's text to white and keeps the yellow W. Both headers leave out the
// "Dichter bij jou" tagline.
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { Resvg } from '@resvg/resvg-js';

const MEDIA_DIR = fileURLToPath(new URL('../.github/media/', import.meta.url));

// Sizes in px of the SVG layout. The MCP logo file is as tall as its symbol.
const MCP = 96;
const WINDESHEIM = MCP * 1.75;
const PLUS = MCP / 2;
const PLUS_LINE = MCP / 28;
const GAP = (MCP * 4) / 7;
const CLEAR_SPACE = MCP;

/** The PNGs' width in pixels: sharp on high-density screens. */
const PNG_WIDTH = 2400;

// The Windesheim logo's text colour, and what it becomes on dark pages.
const WINDESHEIM_TEXT = '#1d1d1b';

const VERSIONS = {
  light: { mcp: 'mcp-logo-black.svg', text: WINDESHEIM_TEXT, plus: '#191919' },
  dark: { mcp: 'mcp-logo-white.svg', text: '#FAFAFA', plus: '#FAFAFA' },
};

/** Rounds a coordinate to two decimals, to keep the SVG short. */
const round = (value) => Number(value.toFixed(2));

/** A logo file's contents: its viewBox, root fill and inner markup. */
function read(file) {
  const svg = readFileSync(join(MEDIA_DIR, 'brand', file), 'utf8');
  const root = svg.match(/<svg[^>]*>/)[0];
  const box = root
    .match(/viewBox="([^"]+)"/)[1]
    .split(/[\s,]+/)
    .map(Number);
  const fill = root.match(/ fill="([^"]*)"/)?.[1];
  const inner = svg.slice(svg.indexOf(root) + root.length, svg.lastIndexOf('</svg>'));
  return { box, fill, inner };
}

/**
 * The Windesheim logo without its tagline, in the given text colour. The
 * tagline is the last of the three text groups; the viewBox is then cropped
 * to what is left.
 */
function windesheim(text) {
  const logo = read('windesheim-logo.svg');
  const groups = [...logo.inner.matchAll(/<g>[\s\S]*?<\/g>/g)];
  if (groups.length !== 3) {
    throw new Error(`expected 3 text groups in windesheim-logo.svg, found ${groups.length}`);
  }
  const tagline = groups[2];
  let inner =
    logo.inner.slice(0, tagline.index) + logo.inner.slice(tagline.index + tagline[0].length);
  inner = inner.replaceAll(`fill="${WINDESHEIM_TEXT}"`, `fill="${text}"`);
  const bbox = new Resvg(
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="${logo.box.join(' ')}">${inner}</svg>`,
  ).getBBox();
  return { box: [bbox.x, bbox.y, bbox.width, bbox.height], fill: undefined, inner };
}

/**
 * A logo drawn at the given height with its left edge at x, centred on
 * middle, as a nested <svg>, and the width it takes.
 */
function place(logo, x, middle, height) {
  const [, , w, h] = logo.box;
  const width = (height * w) / h;
  const fill = logo.fill ? ` fill="${logo.fill}"` : '';
  const pos = `x="${round(x)}" y="${round(middle - height / 2)}" width="${round(width)}" height="${round(height)}"`;
  return {
    width,
    svg: `<svg ${pos} viewBox="${logo.box.map(round).join(' ')}"${fill}>${logo.inner}</svg>`,
  };
}

/** One version of the header, as an SVG document. */
function header({ mcp, text, plus }) {
  const height = CLEAR_SPACE + Math.max(MCP, WINDESHEIM) + CLEAR_SPACE;
  const middle = height / 2;
  let x = CLEAR_SPACE;

  const mcpLogo = place(read(mcp), x, middle, MCP);
  x += mcpLogo.width + GAP;

  const bar = (left, top, width, height) =>
    `<rect x="${round(left)}" y="${round(top)}" width="${round(width)}" height="${round(height)}" fill="${plus}"/>`;
  const plusSign = [
    bar(x, middle - PLUS_LINE / 2, PLUS, PLUS_LINE),
    bar(x + PLUS / 2 - PLUS_LINE / 2, middle - PLUS / 2, PLUS_LINE, PLUS),
  ].join('\n');
  x += PLUS + GAP;

  const windesheimLogo = place(windesheim(text), x, middle, WINDESHEIM);
  x += windesheimLogo.width + CLEAR_SPACE;

  const size = `width="${round(x)}" height="${height}"`;
  return [
    `<svg xmlns="http://www.w3.org/2000/svg" ${size} viewBox="0 0 ${round(x)} ${height}">`,
    mcpLogo.svg,
    plusSign,
    windesheimLogo.svg,
    '</svg>',
  ].join('\n');
}

for (const [name, version] of Object.entries(VERSIONS)) {
  const file = join(MEDIA_DIR, `header-${name}.png`);
  const png = new Resvg(header(version), {
    fitTo: { mode: 'width', value: PNG_WIDTH },
    // The header has no text, so it needs no fonts.
    font: { loadSystemFonts: false },
  })
    .render()
    .asPng();
  writeFileSync(file, png);
  console.log(`wrote ${file}`);
}
