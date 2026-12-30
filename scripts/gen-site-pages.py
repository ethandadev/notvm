#!/usr/bin/env python3
"""Write the website's inner pages, sitemap.xml, feed.xml, llms.txt and the home page's guide list, FAQ
and footer. The output goes in site/ and is committed; scripts/deploy-site.sh ships it. Run from anywhere:

    python3 scripts/gen-site-pages.py

The facts on every page come from README.md and docs/. The release notes for the changelog and the feed are
read from scripts/site-data/releases.json. Its top entry is the version the whole site names;
scripts/site-release.py adds one from docs/releases/.
"""
import hashlib, html, importlib, json, os, re, sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SITE = os.path.join(ROOT, 'site')
BASE = 'https://notvm.ethandadev.com'
GH = 'https://github.com/ethandadev/notvm'
PUBLISHED = '2026-12-21'  # when the inner pages first went up
EDITED = '2026-12-30'  # when their words last changed
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from site_content import PAGES, FAQ, DOCS, GROUPS, RELEASES, VERSION, RELEASED, OLDEST  # noqa: E402
compat = importlib.import_module('gen-compat')

# A release changes the pages too, so it counts as an edit.
TODAY = max(EDITED, RELEASED)

esc = html.escape


def ld(obj):
    return '<script type="application/ld+json">' + json.dumps(obj, separators=(',', ':'), ensure_ascii=False).replace('</', '<\\/') + '</script>'


def path_of(slug):
    return '/film.html' if slug == 'film' else '/' + (slug + '/' if slug else '')


def url_of(slug):
    return BASE + path_of(slug)


def versioned(name):
    """The address of a style sheet or script, with a mark that changes when it does, so that no browser
    pairs new pages with old styles. Run this again after editing one."""
    with open(os.path.join(SITE, name), 'rb') as f:
        return name + '?v=' + hashlib.sha256(f.read()).hexdigest()[:8]


def crumbs_for(page):
    chain = [('Home', '/')] + page.get('crumbs', [])
    chain.append((page['crumb'], path_of(page['slug'])))
    return chain


def breadcrumb_ld(chain):
    return {'@context': 'https://schema.org', '@type': 'BreadcrumbList', 'itemListElement': [
        {'@type': 'ListItem', 'position': i + 1, 'name': n, 'item': BASE + u} for i, (n, u) in enumerate(chain)]}


def page_ld(page):
    u = url_of(page['slug'])
    kind = page.get('kind', 'article')
    base = {'@context': 'https://schema.org', 'url': u, 'mainEntityOfPage': u, 'name': page['h1'], 'headline': page['h1'],
            'description': page['desc'], 'inLanguage': 'en', 'dateModified': page.get('modified', TODAY), 'datePublished': page.get('published', PUBLISHED),
            'image': BASE + page.get('og', SOCIAL)[0], 'author': {'@id': BASE + '/#author'}, 'publisher': {'@id': BASE + '/#author'},
            'isPartOf': {'@id': BASE + '/#site'}}
    if kind == 'howto':
        base['@type'] = 'HowTo'
        base['step'] = [{'@type': 'HowToStep', 'position': i + 1, 'name': n, 'text': t, 'url': u + '#step-' + str(i + 1)}
                        for i, (n, t) in enumerate(page['steps'])]
        base['tool'] = [{'@type': 'HowToTool', 'name': 'A Mac with Apple silicon, on macOS 26'}]
        base['supply'] = [{'@type': 'HowToSupply', 'name': page['supply']}] if page.get('supply') else []
        if not base['supply']:
            del base['supply']
    elif kind == 'collection':
        base['@type'] = 'CollectionPage'
    elif kind == 'web':
        base['@type'] = 'WebPage'
        if page.get('video'):
            base['mainEntity'] = dict({'@type': 'VideoObject', 'publisher': {'@id': BASE + '/#author'}}, **page['video'])
            del base['mainEntityOfPage']
    else:
        base['@type'] = 'TechArticle'
    return base


# The social card: its address, type, size and what it shows.
SOCIAL = ('/img/social.png', 'image/png', 1200, 630, 'The notvm app on a Mac, beside the words It thinks it\'s a laptop.')

NAV = [('Install', '/install/'), ('Guides', '/#guides'), ('Compare', '/compare/'), ('Docs', '/docs/')]
STAR = ('<svg viewBox="0 0 24 24" aria-hidden="true" width="14" height="14"><path d="m12 3 2.7 5.6 6.1.8-4.5 4.2 1.1 6.1L12 16.8 '
        '6.6 19.7l1.1-6.1L3.2 9.4l6.1-.8Z" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"/></svg>')


SKIP = '<a class="skip" href="#main">Skip to the page</a>\n'


def nav_html():
    return ''.join('<a%s href="%s">%s</a>' % (' class="keep"' if n == 'Install' else '', u, n) for n, u in NAV)


def footer_html(rel=''):
    def col(title, links):
        return '<div><h2>' + esc(title) + '</h2><ul>' + ''.join('<li><a href="%s">%s</a></li>' % (esc(u), esc(n)) for n, u in links) + '</ul></div>'
    cols = ''.join(col(t, l) for t, l in GROUPS(rel))
    return ('<footer class="wrap sitefoot"><div class="cols">' + cols + '</div>'
            '<p>The <a href="' + GH + '" rel="noopener">source code</a> is MIT licensed. Made by <a href="https://github.com/ethandadev" rel="noopener">ethandadev</a>.</p>'
            '<p class="fine">Something wrong? <a href="' + GH + '/issues/new?template=bug_report.yml" rel="noopener">Report a bug</a> or '
            '<a href="' + GH + '/blob/main/SUPPORT.md" rel="noopener">get help</a>. A security problem? '
            '<a href="' + GH + '/security/policy" rel="noopener">Report it privately</a>.</p></footer>')


def head(page, jsonld):
    u = url_of(page['slug'])
    t = esc(page['title'])
    d = esc(page['desc'])
    img, kind, wide, high, shows = page.get('og', SOCIAL)
    shows = esc(shows, quote=False)
    return ('<!doctype html>\n<html lang="en">\n<head>\n<meta charset="utf-8">\n<meta name="viewport" content="width=device-width, initial-scale=1">\n'
            '<title>' + t + '</title>\n<meta name="description" content="' + d + '">\n<link rel="canonical" href="' + u + '">\n'
            '<meta name="robots" content="index, follow, max-image-preview:large, max-snippet:-1">\n<meta name="theme-color" content="#f5f5f7" media="(prefers-color-scheme: light)">\n<meta name="theme-color" content="#000000" media="(prefers-color-scheme: dark)">\n'
            '<meta name="author" content="ethandadev">\n<link rel="icon" href="/favicon.ico" sizes="48x48">\n'
            '<link rel="icon" type="image/png" sizes="32x32" href="/favicon-32.png">\n<link rel="icon" type="image/png" sizes="16x16" href="/favicon-16.png">\n'
            '<link rel="apple-touch-icon" sizes="180x180" href="/apple-touch-icon.png">\n<link rel="manifest" href="/site.webmanifest">\n'
            '<link rel="alternate" type="application/atom+xml" title="notvm releases" href="/feed.xml">\n'
            '<meta property="og:type" content="article">\n<meta property="og:site_name" content="notvm">\n<meta property="og:locale" content="en_US">\n'
            '<meta property="og:url" content="' + u + '">\n<meta property="og:title" content="' + t + '">\n<meta property="og:description" content="' + d + '">\n'
            '<meta property="og:image" content="' + BASE + img + '">\n<meta property="og:image:type" content="' + kind + '">\n<meta property="og:image:width" content="' + str(wide) + '">\n'
            '<meta property="og:image:height" content="' + str(high) + '">\n<meta property="og:image:alt" content="' + shows + '">\n'
            '<meta name="twitter:card" content="summary_large_image">\n<meta name="twitter:title" content="' + t + '">\n<meta name="twitter:description" content="' + d + '">\n'
            '<meta name="twitter:image" content="' + BASE + img + '">\n<meta name="twitter:image:alt" content="' + shows + '">\n'
            '<link rel="stylesheet" href="/' + versioned('style.css') + '">\n<link rel="stylesheet" href="/' + versioned('pages.css') + '">\n' + jsonld + '\n</head>\n')


def render(page):
    chain = crumbs_for(page)
    lis = []
    for i, (n, u) in enumerate(chain):
        if i == len(chain) - 1:
            lis.append('<li aria-current="page">' + esc(n) + '</li>')
        else:
            lis.append('<li><a href="%s">%s</a></li>' % (u, esc(n)))
    crumbs = '<div class="crumbs" role="navigation" aria-label="Breadcrumb"><ol>' + ''.join(lis) + '</ol></div>'
    jsonld = ld(breadcrumb_ld(chain)) + '\n' + ld(page_ld(page))
    body = page['body']
    if page.get('kind') == 'howto':
        body = body.replace('<!--steps-->', '<ol class="steps-list">' + ''.join(
            '<li id="step-%d"><h3>%s</h3><p>%s</p></li>' % (i + 1, esc(n), t) for i, (n, t) in enumerate(page['steps'])) + '</ol>')
    related = ''
    if page.get('related'):
        items = []
        for s in page['related']:
            p = PAGES[s]
            items.append('<li><a href="%s"><b>%s</b><span>%s</span></a></li>' % (path_of(s), esc(p['crumb']), esc(p['blurb'])))
        related = '<section class="related"><h2>Related pages</h2><ul>' + ''.join(items) + '</ul></section>'
    cta = ('<section class="cta"><h2>Try it</h2><p>notvm is free and open source. <a href="/install/">Install notvm</a> from a download or with Homebrew, '
           'then read <a href="/docs/">the docs</a>. If it is useful to you, a <a href="' + GH + '" rel="noopener">star on GitHub</a> helps other people find it.</p>'
           '<p><a class="button" href="' + GH + '/releases/latest" rel="noopener">Download notvm for macOS</a></p></section>')
    header = (SKIP + '<header class="bar glass"><a class="name" href="/"><img src="/img/icon-64.png" alt="" width="26" height="26">notvm</a><nav>' +
              nav_html() +
              '<a href="' + GH + '" rel="noopener">GitHub</a><a class="star" href="' + GH + '" rel="noopener" aria-label="Star notvm on GitHub">' + STAR +
              '<span>Star on GitHub</span></a></nav></header>')
    script = '<script src="/%s" defer></script>\n' % versioned(page['script']) if page.get('script') else ''
    out = (head(page, jsonld) + '<body class="inner">\n' + header + '\n<main id="main" class="doc wrap' + page.get('cls', '') + '">\n' + crumbs + '\n<article>\n<h1>' + page['h1'] + '</h1>\n<p class="lead">' +
           page['lead'] + '</p>\n' + body + '\n</article>\n' + related + cta + '\n</main>\n' + footer_html() + '\n' + script + '</body>\n</html>\n')
    if page['slug'] == 'film':
        with open(os.path.join(SITE, 'film.html'), 'w') as f:
            f.write(out)
        return
    d = os.path.join(SITE, page['slug'])
    os.makedirs(d, exist_ok=True)
    open(os.path.join(d, 'index.html'), 'w').write(out)


# ---- the changelog, from release notes ----
def md_inline(s):
    s = esc(s)
    s = re.sub(r'`([^`]+)`', r'<code>\1</code>', s)
    s = re.sub(r'\*\*([^*]+)\*\*', r'<strong>\1</strong>', s)
    s = re.sub(r'\[([^\]]+)\]\((https?://[^)\s]+)\)', r'<a href="\2" rel="noopener">\1</a>', s)
    return s


def md_block(text, top=3):
    out, lst = [], False
    for line in text.replace('\r', '').split('\n'):
        line = line.rstrip()
        m = re.match(r'^(#{1,6})\s+(.*)$', line)
        b = re.match(r'^\*\*([^*]+)\*\*:?$', line)
        li = re.match(r'^\s*[-*]\s+(.*)$', line)
        if li:
            if not lst:
                out.append('<ul>')
                lst = True
            out.append('<li>' + md_inline(li.group(1)) + '</li>')
            continue
        if lst:
            out.append('</ul>')
            lst = False
        if m:
            out.append('<h%d>%s</h%d>' % (top + 1, md_inline(m.group(2)), top + 1))
        elif b:
            out.append('<h%d>%s</h%d>' % (top + 1, md_inline(b.group(1)), top + 1))
        elif line.strip():
            out.append('<p>' + md_inline(line) + '</p>')
    if lst:
        out.append('</ul>')
    return '\n'.join(out)


def changelog_body():
    parts = []
    for r in RELEASES:
        v = r['tag'].lstrip('v')
        parts.append('<section class="release" id="v%s"><h2>notvm %s</h2><p class="fine"><time datetime="%s">%s</time> &middot; <a href="%s/releases/tag/%s" rel="noopener">Release page on GitHub</a></p>%s</section>'
                     % (v, v, r['date'], r['nice'], GH, r['tag'], md_block(r['body'], 2)))
    return '\n'.join(parts)


PAGES['changelog']['body'] = '<p class="fine">Newest first. These are the release notes, from ' + VERSION + ' back to ' + OLDEST + '. <a href="/feed.xml">Atom feed of releases</a></p>\n' + changelog_body()


def docs_body():
    out = []
    for title, items in DOCS:
        out.append('<h2>' + esc(title) + '</h2><ul class="doclist">')
        for path, name, summary in items:
            out.append('<li><a href="%s/blob/main/%s" rel="noopener"><b>%s</b></a><span>%s</span></li>' % (GH, path, esc(name), summary))
        out.append('</ul>')
    return '\n'.join(out)


PAGES['docs']['body'] = docs_body()

PAGES['compatibility']['body'] = compat.LIST_START + compat.site_body() + compat.LIST_END
PAGES['compatibility']['modified'] = max(TODAY, PAGES['compatibility']['published'], compat.site_date())

# ---- write the pages ----
for slug, page in PAGES.items():
    page['slug'] = slug
    render(page)


# ---- the home page: guide list, FAQ, footer, FAQ JSON-LD ----
def replace_between(text, start, end, new, anchor=None, before=True):
    pat = re.compile(re.escape(start) + r'.*?' + re.escape(end), re.S)
    block = start + '\n' + new + '\n' + end
    if pat.search(text):
        return pat.sub(lambda m: block, text)
    assert anchor and anchor in text, anchor
    return text.replace(anchor, block + '\n' + anchor if before else anchor + '\n' + block, 1)


home_path = os.path.join(SITE, 'index.html')
home = open(home_path).read()
guides = ''.join('<li><a href="/%s/"><b>%s</b><span>%s</span></a></li>' % (s, esc(PAGES[s]['crumb']), esc(PAGES[s]['blurb'])) for s in
                 ['debian-on-mac', 'ubuntu-on-apple-silicon', 'fedora-on-apple-silicon', 'arch-linux-arm-on-mac', 'alpine-linux-on-mac',
                  'freebsd-openbsd-on-apple-silicon', 'windows-11-arm-on-mac'])
learn = ''.join('<li><a href="/%s/"><b>%s</b><span>%s</span></a></li>' % (s, esc(PAGES[s]['crumb']), esc(PAGES[s]['blurb'])) for s in
                ['3d-graphics', 'snapshots-and-suspend', 'realistic-hardware', 'x86-programs-on-arm-linux', 'networking', 'command-line'])
comp = ''.join('<li><a href="/%s/"><b>%s</b><span>%s</span></a></li>' % (s, esc(PAGES[s]['crumb']), esc(PAGES[s]['blurb'])) for s in
               ['compare', 'compare/utm', 'compare/parallels', 'compare/vmware-fusion', 'compare/apple-virtualization-framework'])
section = ('<section id="guides" class="wrap more"><h2 class="reveal">Run what you like.</h2>'
           '<p class="sub reveal">Guides for each system you can run, with what works and what hasn&rsquo;t been tried.</p>'
           '<ul class="cards reveal">' + guides + '</ul>'
           '<h3>How it works</h3><ul class="cards reveal">' + learn + '</ul>'
           '<h3>Next to other virtual machines</h3><ul class="cards reveal">' + comp + '</ul>'
           '<p class="fine"><a href="/install/">Install notvm</a> &middot; <a href="/compatibility/">What works</a> &middot; <a href="/docs/">All the docs</a> &middot; <a href="/changelog/">What changed in each release</a></p></section>')
faq_html = ('<section id="faq" class="wrap faq"><h2 class="reveal">Questions people ask.</h2>' +
            ''.join('<div class="reveal"><h3>%s</h3><p>%s</p></div>' % (esc(q), a) for q, a in FAQ) + '</section>')
home = replace_between(home, '<!--guides-start-->', '<!--guides-end-->', section + '\n' + faq_html, anchor='  <section class="finale">')
faq_ld = ld({'@context': 'https://schema.org', '@type': 'FAQPage', '@id': BASE + '/#faq', 'mainEntity': [
    {'@type': 'Question', 'name': q, 'acceptedAnswer': {'@type': 'Answer', 'text': re.sub(r'<[^>]+>', '', a).replace('&rsquo;', '\u2019').replace('&amp;', '&')}} for q, a in FAQ]})
home = replace_between(home, '<!--faq-ld-start-->', '<!--faq-ld-end-->', faq_ld, anchor='</head>')
fm = re.search(r'<footer class="wrap">.*?</footer>', home, re.S)
if fm:
    home = home.replace(fm.group(0), '<!--footer-start-->\n' + footer_html() + '\n<!--footer-end-->')
else:
    home = replace_between(home, '<!--footer-start-->', '<!--footer-end-->', footer_html(), anchor='<footer')
home, n = re.subn(r'"softwareVersion":"[^"]*"', '"softwareVersion":"%s"' % VERSION, home)
assert n == 1, 'softwareVersion'
for name in ('style.css', 'pages.css', 'glass.js', 'app.js', 'story.js'):
    home, n = re.subn(r'(href|src)="%s(\?v=\w+)?"' % re.escape(name), lambda m: '%s="%s"' % (m.group(1), versioned(name)), home)
    assert n == 1, name
open(home_path, 'w').write(home)

# ---- sitemap, feed, llms.txt ----
urls = [('/', TODAY, '1.0')]
for slug, page in PAGES.items():
    urls.append((path_of(slug), page.get('modified', TODAY), '0.8' if page.get('kind') != 'web' else '0.6'))
sm = '<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n' + ''.join(
    '  <url><loc>%s%s</loc><lastmod>%s</lastmod></url>\n' % (BASE, u, m) for u, m, _ in urls) + '</urlset>\n'
open(os.path.join(SITE, 'sitemap.xml'), 'w').write(sm)

entries = ''
for r in RELEASES:
    v = r['tag'].lstrip('v')
    entries += ('<entry><title>notvm %s</title><id>%s/releases/tag/%s</id><link rel="alternate" type="text/html" href="%s/releases/tag/%s"/>'
                '<updated>%sT12:00:00Z</updated><author><name>ethandadev</name></author><content type="html">%s</content></entry>\n'
                % (v, GH, r['tag'], GH, r['tag'], r['date'], esc(md_block(r['body'], 2))))
feed = ('<?xml version="1.0" encoding="utf-8"?>\n<feed xmlns="http://www.w3.org/2005/Atom"><title>notvm releases</title>'
        '<subtitle>Release notes for notvm, a free virtual machine for Macs with Apple silicon</subtitle><id>%s/feed.xml</id>'
        '<link rel="self" type="application/atom+xml" href="%s/feed.xml"/><link rel="alternate" type="text/html" href="%s/changelog/"/>'
        '<updated>%sT12:00:00Z</updated>\n%s</feed>\n' % (BASE, BASE, BASE, RELEASES[0]['date'], entries))
open(os.path.join(SITE, 'feed.xml'), 'w').write(feed)

lines = ['# notvm', '',
         '> notvm is a free, open-source (MIT) virtual machine app for Macs with Apple silicon (M1 or newer, macOS 26). It runs ARM Linux, '
         'FreeBSD, OpenBSD and Windows 11 ARM guests and tries to look like real laptop hardware to the system inside. Nothing is installed in '
         'the guest. It is written in Rust on Apple\'s Hypervisor.framework, with a SwiftUI app. Latest release: ' + VERSION + '. Source: ' + GH + '.', '',
         'Facts and limits: guests are ARM only (no x86 systems; x86-64 Linux programs can run slowly through box64). Windows 11 installs and '
         'runs to the desktop but little beyond that has been tested (on a new 1.0.0 machine, only the start of its installer), and Windows has no graphics acceleration. 3D is experimental, off by '
         'default and Linux only. notvm does not hide completely; the project publishes a scorecard with its failures left in.', '']
lines += ['## Main pages', '- [Home](%s/): what notvm is and what it does' % BASE,
          '- [Install](%s/install/): the download or Homebrew, and the first run' % BASE,
          '- [Film](%s/film.html): the film, 53 seconds, and what it shows in words' % BASE]
lines += ['', '## Guides: running a system on a Mac with Apple silicon']
for s in ['debian-on-mac', 'ubuntu-on-apple-silicon', 'fedora-on-apple-silicon', 'arch-linux-arm-on-mac', 'alpine-linux-on-mac',
          'freebsd-openbsd-on-apple-silicon', 'windows-11-arm-on-mac']:
    lines.append('- [%s](%s/%s/): %s' % (PAGES[s]['h1'], BASE, s, PAGES[s]['desc']))
lines += ['', '## How it works']
for s in ['3d-graphics', 'snapshots-and-suspend', 'realistic-hardware', 'x86-programs-on-arm-linux', 'networking', 'command-line']:
    lines.append('- [%s](%s/%s/): %s' % (PAGES[s]['h1'], BASE, s, PAGES[s]['desc']))
lines += ['', '## Comparisons (written from the project\'s own facts, limits included)']
for s in ['compare', 'compare/utm', 'compare/parallels', 'compare/vmware-fusion', 'compare/apple-virtualization-framework']:
    lines.append('- [%s](%s/%s/): %s' % (PAGES[s]['h1'], BASE, s, PAGES[s]['desc']))
lines += ['', '## Reference', '- [Docs index](%s/docs/): every page of the project\'s documentation, with a summary' % BASE,
          '- [What works](%s/compatibility/): systems, programs and games tried, with the result and the version of each' % BASE,
          '- [Changelog](%s/changelog/): release notes, %s to %s' % (BASE, OLDEST, VERSION), '- [Release feed](%s/feed.xml): Atom' % BASE, '- [Sitemap](%s/sitemap.xml)' % BASE,
          '', '## Optional', '- [Source code and README](%s)' % GH, '- [Releases](%s/releases)' % GH, '']
open(os.path.join(SITE, 'llms.txt'), 'w').write('\n'.join(lines))

# ---- the 404 page (the server has to be told to use it: error_page 404 /404.html;) ----
nf = dict(slug='404', title='Page not found | notvm', desc='That page is not on the notvm website.', h1='That page isn\u2019t here.')
header404 = (SKIP + '<header class="bar glass"><a class="name" href="/"><img src="/img/icon-64.png" alt="" width="26" height="26">notvm</a><nav>' +
             nav_html() + '<a class="star" href="' + GH + '" rel="noopener" aria-label="Star notvm on GitHub">' + STAR + '<span>Star on GitHub</span></a></nav></header>')
h404 = head(nf, '').replace('<meta name="robots" content="index, follow, max-image-preview:large, max-snippet:-1">', '<meta name="robots" content="noindex">')
h404 = h404.replace('<link rel="canonical" href="' + BASE + '/404/">\n', '')
open(os.path.join(SITE, '404.html'), 'w').write(h404 + '<body class="inner">\n' + header404 + '\n<main id="main" class="doc wrap"><article><h1>That page isn\u2019t here.</h1>'
    '<p class="lead">The address may have changed, or have a typing slip. These are the places people usually mean.</p>'
    '<ul class="doclist"><li><a href="/"><b>The notvm home page</b></a><span>A virtual machine for your Mac that thinks it\u2019s a laptop.</span></li>'
    '<li><a href="/install/"><b>Install notvm</b></a><span>The download or Homebrew.</span></li><li><a href="/docs/"><b>The docs</b></a><span>Every page, with a summary.</span></li>'
    '<li><a href="/compare/"><b>Compare</b></a><span>notvm next to UTM, Parallels and VMware Fusion.</span></li>'
    '<li><a href="' + GH + '/issues" rel="noopener"><b>Report a broken link</b></a><span>On GitHub.</span></li></ul></article></main>' + footer_html() + '\n</body>\n</html>\n')
print(len(PAGES), 'pages written')
