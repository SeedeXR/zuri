// The docs site: every Markdown file under docs/, and the READMEs of the Unity package,
// the Unreal plugin and the editor, as pages in the brand (brand/tokens.css, brand/docs.css,
// the logo), written to target/site. Run `node scripts/build-docs.mjs`, then open
// target/site/index.html: the pages link to each other by relative paths, so the site
// works from a folder as well as from a server.
//
// A link to something in the repository that is not a page goes to GitHub. The build
// fails on a link to a file that is not in the repository (as git has it: what is ignored
// is not), on a link to a heading that no page has, and on a link written as HTML, which
// it would not see.
import { Marked, Renderer } from 'marked';
import { execFileSync } from 'node:child_process';
import { cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join, posix } from 'node:path';

const repo = join(import.meta.dirname, '..');
const out = join(repo, 'target', 'site');
const github = 'https://github.com/SeedeXR/zuri';
// What is in the repository: tracked, or new and not ignored.
const files = execFileSync('git', ['ls-files', '--cached', '--others', '--exclude-standard'], { cwd: repo, encoding: 'utf8', maxBuffer: 64 << 20 }).split('\n');
const there = (path) => files.some((file) => file === path || file.startsWith(`${path}/`));

// Where each page comes from (a path in the repository) and where it goes (one in the site).
const beside = { 'integrations/unity/README.md': 'unity.html', 'integrations/unreal/Zuri/README.md': 'unreal.html', 'integrations/apple/README.md': 'swift.html', 'integrations/android/README.md': 'android.html', 'integrations/flutter/README.md': 'flutter.html', 'integrations/react-native/README.md': 'react-native.html', 'apps/editor/README.md': 'editor.html' };
const inDocs = files.filter((file) => file.startsWith('docs/') && file.endsWith('.md'));
const pages = { ...Object.fromEntries(inDocs.map((file) => [file, file === 'docs/README.md' ? 'index.html' : file.slice(5).replace(/\.md$/, '.html')])), ...beside };

// A heading's anchor, as GitHub makes it: lower case, punctuation dropped, a hyphen for each space.
const slug = (heading) =>
  heading
    .toLowerCase()
    .replace(/[^\p{L}\p{N}_\- ]/gu, '')
    .replaceAll(' ', '-');
const escape = (text) => text.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('"', '&quot;');
// From one place in the site to another.
const hop = (from, to) => posix.relative(posix.dirname(from), to);

// (Pictures are copied while the pages are read: what an earlier build left goes first.)
rmSync(out, { recursive: true, force: true });
const built = {}; // by source: its title, its HTML, the anchors it has, the anchors it links to
for (const [source, page] of Object.entries(pages)) {
  const here = (built[source] = { page, title: '', ids: new Set(), wants: [] });
  const marked = new Marked({
    walkTokens(token) {
      if (token.type === 'html' && /\s(?:href|src)\s*=/i.test(token.raw)) throw new Error(`${source}: a link or a picture written as HTML is not checked: write it as Markdown (${token.raw.trim().slice(0, 60)})`);
      if ((token.type !== 'link' && token.type !== 'image') || URL.canParse(token.href)) return;
      const [path, hash] = token.href.split('#');
      const target = path ? posix.join(posix.dirname(source), path) : source;
      if (!there(target)) throw new Error(`${source}: "${token.href}" is not in the repository`);
      if (token.type === 'image') {
        // A picture comes along, under the path it has in the repository.
        cpSync(join(repo, target), join(out, 'files', target));
        token.href = hop(page, `files/${target}`);
      } else if (pages[target]) {
        if (hash) here.wants.push([target, hash]);
        token.href = hop(page, pages[target]) + (hash ? `#${hash}` : '');
      } else {
        // (To a folder as well: GitHub sends a `blob` address of one on to its `tree`.)
        token.href = `${github}/blob/main/${target}${hash ? `#${hash}` : ''}`;
      }
    },
    renderer: {
      heading({ tokens, depth }) {
        const plain = this.parser.parseInline(tokens, this.parser.textRenderer);
        // (A heading that is on the page already gets -1, -2 and so on after its anchor, as on GitHub.)
        let [id, again] = [slug(plain), 0];
        while (here.ids.has(id)) id = `${slug(plain)}-${++again}`;
        here.ids.add(id);
        here.title ||= plain;
        return `<h${depth} id="${id}">${this.parser.parseInline(tokens)}</h${depth}>\n`;
      },
      // (A wide table scrolls by itself, not the page.)
      table(token) {
        return `<div class="table">${Renderer.prototype.table.call(this, token)}</div>\n`;
      },
    },
  });
  here.html = marked.parse(readFileSync(join(repo, source), 'utf8'));
  if (!here.title) throw new Error(`${source} has no heading to take its title from`);
}
for (const [source, { wants }] of Object.entries(built)) {
  for (const [target, hash] of wants) {
    if (!built[target].ids.has(hash)) throw new Error(`${source}: no heading "#${hash}" in ${target}`);
  }
}

// The pages in the order the front page names them, then the rest; grouped by where they are.
const named = [...built['docs/README.md'].html.matchAll(/href="([^":]+\.html)(?:#[^"]*)?"/g)].map((link) => link[1]);
const order = (page) => (page === 'index.html' ? -1 : named.includes(page) ? named.indexOf(page) : named.length);
const group = (page) => ({ user: 'Using Zuri', dev: 'Working on Zuri', reference: 'Reference' })[page.split('/')[0]] ?? (Object.values(beside).includes(page) ? 'Using Zuri' : 'Zuri');
const listed = Object.values(built).sort((a, b) => order(a.page) - order(b.page) || a.page.localeCompare(b.page));
const groups = ['Zuri', 'Using Zuri', 'Reference', 'Working on Zuri'];

mkdirSync(out, { recursive: true });
for (const file of ['tokens.css', 'zuri-logo.svg']) cpSync(join(repo, 'brand', file), join(out, file));
// The logo is a mask over the text colour (brand/README.md). It is written into the
// stylesheet: a browser does not load a mask from another file of a site opened from a folder.
const logo = readFileSync(join(repo, 'brand', 'zuri-logo.svg')).toString('base64');
writeFileSync(join(out, 'docs.css'), `${readFileSync(join(repo, 'brand', 'docs.css'), 'utf8')}.logo { mask-image: url(data:image/svg+xml;base64,${logo}); }\n`);
for (const { page, title, html } of listed) {
  const to = (target) => hop(page, target);
  const nav = groups
    .map((name) => {
      const links = listed.filter((other) => group(other.page) === name);
      const items = links.map((other) => `<li><a href="${to(other.page)}"${other.page === page ? ' aria-current="page"' : ''}>${other.page === 'index.html' ? 'Overview' : escape(other.title)}</a></li>`);
      return `<h2>${name}</h2><ul>${items.join('')}</ul>`;
    })
    .join('');
  const text = `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${escape(title)} - Zuri</title>
<link rel="icon" href="${to('zuri-logo.svg')}">
<link rel="stylesheet" href="${to('tokens.css')}">
<link rel="stylesheet" href="${to('docs.css')}">
</head>
<body>
<header><a class="home" href="${to('index.html')}"><span class="logo"></span>Zuri</a><a class="pages" href="#pages">Pages</a><a href="${github}">GitHub</a></header>
<div class="frame">
<nav id="pages" aria-label="Pages">${nav}</nav>
<main>
${html}</main>
</div>
</body>
</html>
`;
  mkdirSync(dirname(join(out, page)), { recursive: true });
  writeFileSync(join(out, page), text);
}
console.log(`docs site: ${listed.length} pages in ${out}`);
