#!/usr/bin/env python3
"""Write the tables of docs/compatibility.md from docs/compat/systems.json and docs/compat/apps.json, and the
list of the website's page /compatibility/ from the same two files and that document.

    python3 scripts/gen-compat.py            write them
    python3 scripts/gen-compat.py --check    only say whether they are up to date (exit 1 if not)

Only what stands between the "compat:NAME" and "/compat:NAME" comments is replaced; the rest is written by hand.
The website's page is made whole by scripts/gen-site-pages.py, which gets its body from site_body() here. The
page also shows words written by hand in the document: the conditions of the runs and the table of what was tried
earlier. So run this after a change of either data file or of those words.
"""
import html, json, os, re, sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
PAGE = os.path.join(ROOT, 'docs', 'compatibility.md')
SITE_PAGE = os.path.join(ROOT, 'site', 'compatibility', 'index.html')
DOCS = 'https://github.com/ethandadev/notvm/blob/main/docs/'
LIST_START, LIST_END = '<!--compat-list-->\n', '\n<!--/compat-list-->'
RESULTS = {'works': '**works**', 'issues': '**works, with issues**', 'broken': '**does not work**',
           'started only': 'started only', 'not tried': 'not tried', 'no arm64 build': 'no ARM build'}
TRIED = ('works', 'issues', 'broken')
FAULTS = {'none': '', 'notvm': "notvm's", 'the program': "the program's", 'the system': "the system's",
          'unknown': 'not known'}


def load(name):
    with open(os.path.join(ROOT, 'docs', 'compat', name + '.json'), encoding='utf-8') as f:
        rows = json.load(f)
    for r in rows:
        if r['result'] not in RESULTS or r['fault'] not in FAULTS:
            sys.exit(f"{name}.json: {r['name']}: unknown result or fault")
    return rows


def table(head, rows):
    lines = [head, ['---'] * len(head)] + rows
    return '\n'.join('| ' + ' | '.join(str(c).replace('|', '\\|') for c in r) + ' |' for r in lines)


def sentences(*parts):
    return '. '.join(p.rstrip('.') for p in parts if p)


def count(rows):
    n = {k: sum(r['result'] == k for r in rows) for k in RESULTS}
    text = f"{n['works']} work, {n['issues']} work with issues, {n['broken']} {'does' if n['broken'] == 1 else 'do'} not work"
    if n['started only']:
        text += f", {n['started only']} {'was' if n['started only'] == 1 else 'were'} only started"
    if n['not tried'] + n['no arm64 build']:
        text += f", {n['not tried'] + n['no arm64 build']} were not tried or have no ARM build"
    return f'{len(rows)} in all: {text}.'


def systems():
    rows = load('systems')
    return count(rows) + '\n\n' + table(
        ['System', 'notvm', 'Result', 'What was done', 'What to know', 'Not tried'],
        [[f"**{r['name']}** {r['version']}", r['notvm'], RESULTS[r['result']], r['did'], r['problems'], r['not_tried']]
         for r in rows])


def problems():
    rows = [r for r in load('apps') if r['result'] in ('issues', 'broken')]
    rows.sort(key=lambda r: (r['fault'] != 'notvm', r['result'] != 'broken'))
    return table(['Program', 'notvm', 'Result', 'Whose fault', 'What was done', 'What is wrong'],
                 [[f"**{r['name']}** {r['version']}", r['notvm'], RESULTS[r['result']], FAULTS[r['fault']], r['did'],
                   r['note']] for r in rows])


def apps():
    rows = load('apps')
    out = [count(rows)]
    for group in dict.fromkeys(r['group'] for r in rows):
        out += [f'#### {group}', table(
            ['Program', 'notvm', '3D', 'Result', 'What was done, and what to know'],
            [[f"**{r['name']}** {r['version']}", r['notvm'], r['three_d'], RESULTS[r['result']],
              r['did'] + ' (see above)' if r['result'] in ('issues', 'broken') else sentences(r['did'], r['note'])]
             for r in rows if r['group'] == group and r['result'] in TRIED + ('started only',)])]
    out += ['#### Not tried', table(['Program', 'Why'], [
        [f"**{r['name']}**", sentences(r['did'], r['note'])] for r in rows if r['result'] in ('not tried', 'no arm64 build')])]
    return '\n\n'.join(out)


# ---- the website's page ----
# The states a visitor can filter by.
STATES = (('works', 'Works'), ('issues', 'Works with issues'), ('broken', 'Does not work'), ('started', 'Only started'),
          ('untried', 'Not tried'))
# What each result of the data is filtered as, and what the page calls it.
SHOWN = {'works': ('works', 'Works'), 'issues': ('issues', 'Works, with issues'), 'broken': ('broken', 'Does not work'),
         'started only': ('started', 'Only started'), 'not tried': ('untried', 'Not tried'),
         'no arm64 build': ('untried', 'No ARM build')}
# The same for the words of the hand-written table of what was tried earlier.
EARLIER = {'works': ('works', 'Works'), 'works, with limits': ('issues', 'Works, with limits'), 'boots': ('started', 'Boots'),
           'not proven': ('started', 'Not proven'), "doesn't run": ('broken', 'Doesn\u2019t run')}
THREE_D = {'off': 'off', 'opengl': 'OpenGL', 'vulkan': 'Vulkan', 'opengl and vulkan': 'OpenGL and Vulkan',
           'opengl (virgl)': 'OpenGL'}


def inline(s):
    """The little Markdown that the data and the document use, as HTML."""
    s = html.escape(s, quote=False)
    s = re.sub(r'`([^`]+)`', r'<code>\1</code>', s)
    s = re.sub(r'\*\*([^*]+)\*\*', r'<strong>\1</strong>', s)

    def link(m):
        url = m.group(2) if '://' in m.group(2) else DOCS + m.group(2)
        return '<a href="%s" rel="noopener">%s</a>' % (url.replace('"', '&quot;'), m.group(1))
    return re.sub(r'\[([^\]]+)\]\(([^)\s]+)\)', link, s)


def between(text, start, end):
    """What the document says between two of its lines. It stops the script if either is gone."""
    a = text.find(start)
    b = text.find(end, a + len(start))
    if a < 0 or b < 0:
        sys.exit(f'{PAGE}: the website needs the text between "{start.strip()}" and "{end.strip()}"')
    return text[a + len(start):b].strip()


def paragraphs(text):
    return ''.join('<p>%s</p>' % inline(' '.join(p.split('\n'))) for p in re.split(r'\n\s*\n', text) if p.strip())


def entry(level, name, result, version='', parts=(), more=()):
    """One system or program. `parts` are (class, HTML) shown, `more` is behind "What was done"."""
    state, word = result
    version = '' if version in ('', '-') else ' <span class="version">%s</span>' % inline(version)
    out = ['<li class="compat-item" data-state="%s" data-name="%s">' % (state, html.escape(name.lower())),
           '<h%d>%s%s</h%d>' % (level, inline(name), version, level),
           '<p class="state %s">%s</p>' % (state, word)]
    out += ['<p%s>%s</p>' % (' class="%s"' % c if c else '', t) for c, t in parts if t]
    if more:
        out.append('<details><summary>What was done<span class="sr"> with %s</span></summary>%s</details>' % (
            html.escape(name), ''.join('<p>%s</p>' % t for t in more if t)))
    return ''.join(out) + '</li>'


def group(items):
    return '<ul class="compat-list">\n' + '\n'.join(items) + '\n</ul>'


def labelled(label, text):
    return f'{label}: {inline(text)}' if text else ''


def tried_with(version):
    return f'Tried with notvm {inline(version)}'


def whose(r):
    return labelled('Whose fault', FAULTS[r['fault']]) if r['result'] in ('issues', 'broken') else ''


def site_body(text=None):
    """The body of /compatibility/: all of it, so that the page reads whole without the script."""
    if text is None:
        with open(PAGE, encoding='utf-8') as f:
            text = f.read()
    system_rows, app_rows = load('systems'), load('apps')

    system_items = [entry(3, r['name'], SHOWN[r['result']], r['version'], [
        ('tried', tried_with(r['notvm'])), ('', inline(r['problems'])), ('', whose(r)),
        ('fine', labelled('Not tried', r['not_tried']))], [inline(r['did'])]) for r in system_rows]

    intro = re.search(r'These were tried earlier, with notvm (.+?), and not again', text)
    if not intro:
        sys.exit(f'{PAGE}: the sentence "These were tried earlier, with notvm ..., and not again" is gone')
    table_text = re.compile(r':\n\n((?:\|.*\n)+)').match(text, intro.end())
    rows = table_text.group(1).splitlines()[2:] if table_text else []
    if not rows:
        sys.exit(f'{PAGE}: the table of what was tried earlier is not after its sentence')
    earlier_items = []
    for line in rows:
        cells = [c.strip() for c in line.strip().strip('|').split('|')]
        if len(cells) != 3 or cells[1].strip('*') not in EARLIER:
            sys.exit(f'{PAGE}: a row of the earlier table that the website does not know: {line}')
        earlier_items.append(entry(3, cells[0].strip('*'), EARLIER[cells[1].strip('*')], parts=[
            ('tried', tried_with(intro.group(1)) + ', not again'), ('', inline(cells[2]))]))
    after_earlier = text[table_text.end():text.index('\n## ', table_text.end())].strip()

    def app(r):
        if r['result'] not in TRIED + ('started only',):
            return entry(4, r['name'], SHOWN[r['result']], parts=[('', labelled('Why', sentences(r['did'], r['note'])))])
        if r['three_d'] not in THREE_D:
            sys.exit(f"apps.json: {r['name']}: unknown three_d")
        return entry(4, r['name'], SHOWN[r['result']], r['version'],
                     [('tried', tried_with(r['notvm'])), ('', inline(r['note'])), ('', whose(r))],
                     [inline(r['did']), '3D: ' + THREE_D[r['three_d']]])

    tried = [r for r in app_rows if r['result'] in TRIED + ('started only',)]
    app_groups = [(g, [app(r) for r in tried if r['group'] == g]) for g in dict.fromkeys(r['group'] for r in tried)]
    untried = [app(r) for r in app_rows if r not in tried]
    if untried:
        app_groups.append(('Not tried', untried))

    total = len(system_items) + len(earlier_items) + len(app_rows)
    choices = ''.join('<label><input type="radio" name="state" value="%s"%s> %s</label>' % (v, '' if v else ' checked', n)
                      for v, n in (('', 'All'),) + STATES)
    out = [
        # Hidden until the script runs: without it there is nothing to filter with, only the whole list.
        '<form class="compat-filter" role="search" hidden>',
        '<label class="compat-name">Filter by name<input type="search" name="name" autocomplete="off" spellcheck="false"></label>',
        '<fieldset><legend>State</legend>' + choices + '</fieldset>',
        f'<p class="compat-count" role="status">{total} in the list</p></form>',
        '<div class="compat-jump" role="navigation" aria-label="Parts of the list"><a href="#systems">Systems</a>'
        '<a href="#earlier">Tried earlier</a><a href="#programs">Programs and games</a></div>',
        '<p class="compat-none" hidden>Nothing here matches. A name that isn\u2019t listed was not tried.</p>',
        '<section class="compat-part" id="systems"><h2>Systems</h2>',
        paragraphs(between(text, '\n## Systems\n', '<!-- compat:systems -->')),
        group(system_items), '</section>',
        '<section class="compat-part" id="earlier"><h2>Tried earlier</h2>',
        paragraphs(intro.group(0) + '.'),
        group(earlier_items), paragraphs(after_earlier), '</section>',
        '<section class="compat-part" id="programs"><h2>Programs and games in a Linux guest</h2>',
        paragraphs(between(text, '\n## Apps and games in a Linux guest\n', '### What has a problem'))]
    for name, items in app_groups:
        out += ['<section class="compat-group"><h3>%s</h3>' % inline(name), group(items), '</section>']
    out += ['</section>',
            '<p>The <a href="%scompatibility.md" rel="noopener">full document</a> has these results as tables, and what was found in '
            'earlier runs, with Godot and with Windows programs under Wine.</p>' % DOCS]
    return '\n'.join(out)


def site_date():
    """The day of the newest run in the data."""
    return max(r['date'] for name in ('systems', 'apps') for r in load(name))


def site_page(body):
    """The website's page as it is, and with this body in its place; (None, None) if it was never made."""
    try:
        with open(SITE_PAGE, encoding='utf-8') as f:
            old = f.read()
    except FileNotFoundError:
        return None, None
    if old.count(LIST_START) != 1 or old.count(LIST_END) != 1:
        sys.exit(f'{SITE_PAGE}: the marks of the list are gone: run python3 scripts/gen-site-pages.py')
    before, rest = old.split(LIST_START)
    return old, before + LIST_START + body + LIST_END + rest.split(LIST_END)[1]


def main():
    with open(PAGE, encoding='utf-8') as f:
        old = page = f.read()
    for name, make in (('systems', systems), ('problems', problems), ('apps', apps)):
        start, end = f'<!-- compat:{name} -->\n', f'<!-- /compat:{name} -->'
        if page.count(start) != 1 or page.count(end) != 1:
            sys.exit(f'{PAGE}: "{start.strip()}" and "{end}" must each be there once')
        before, rest = page.split(start)
        page = before + start + make() + '\n' + end + rest.split(end)[1]
    old_site, new_site = site_page(site_body(page))
    if '--check' in sys.argv[1:]:
        stale = []
        if page != old:
            stale.append('docs/compatibility.md is out of date: run python3 scripts/gen-compat.py')
        if old_site is None:
            stale.append('site/compatibility/index.html is missing: run python3 scripts/gen-site-pages.py')
        elif new_site != old_site:
            stale.append('site/compatibility/index.html is out of date: run python3 scripts/gen-compat.py')
        if stale:
            sys.exit('\n'.join(stale))
        return
    if page != old:
        with open(PAGE, 'w', encoding='utf-8') as f:
            f.write(page)
    if old_site is None:
        print('site/compatibility/index.html is not there yet: run python3 scripts/gen-site-pages.py')
    elif new_site != old_site:
        with open(SITE_PAGE, 'w', encoding='utf-8') as f:
            f.write(new_site)


if __name__ == '__main__':
    main()
