#!/usr/bin/env python3
"""Put a release on the website. On release day, from anywhere:

    python3 scripts/site-release.py 1.0.0 [YYYY-MM-DD]

It takes the notes from docs/releases/<version>.md into scripts/site-data/releases.json and writes the pages
again, so the changelog, the feed, the sitemap and every mention of the latest version follow. The date is the
one given, or the one already recorded for this version, or today. Run it again after the notes change.
It refuses while the notes still say they are a draft or have an open TO CONFIRM or TO FILL IN line.
It deploys nothing.
"""
import datetime, json, os, re, subprocess, sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DATA = os.path.join(ROOT, 'scripts', 'site-data', 'releases.json')
OPEN = re.compile(r'^\W*Draft\b|TO CONFIRM|TO FILL IN')


def main(args):
    if len(args) not in (1, 2) or not re.fullmatch(r'\d+\.\d+\.\d+', args[0]):
        sys.exit('usage: python3 scripts/site-release.py VERSION [YYYY-MM-DD]')
    version, tag = args[0], 'v' + args[0]
    name = os.path.join('docs', 'releases', version + '.md')
    with open(os.path.join(ROOT, name), encoding='utf-8') as f:
        body = f.read().strip()
    still = ['  %s:%d: %s' % (name, i, line[:100]) for i, line in enumerate(body.split('\n'), 1) if OPEN.search(line)]
    if still:
        sys.exit('The notes for %s are not finished; nothing was changed.\n%s' % (version, '\n'.join(still)))
    if not body:
        sys.exit(name + ' is empty; nothing was changed.')

    with open(DATA, encoding='utf-8') as f:
        releases = json.load(f)
    old = next((r for r in releases if r['tag'] == tag), None)
    others = [r for r in releases if r['tag'] != tag]

    def number(t):
        return tuple(map(int, t.lstrip('v').split('.')))

    if others and number(tag) < number(others[0]['tag']):
        sys.exit('%s is older than %s, the latest on the site; nothing was changed.' % (version, others[0]['tag']))
    day = datetime.date.fromisoformat(args[1]) if len(args) == 2 else (
        datetime.date.fromisoformat(old['date']) if old else datetime.date.today())
    entry = {'tag': tag, 'date': day.isoformat(), 'nice': '%d %s' % (day.day, day.strftime('%B %Y')), 'body': body}
    with open(DATA, 'w', encoding='utf-8') as f:
        f.write(json.dumps([entry] + others, indent=1, ensure_ascii=False))
    subprocess.run([sys.executable, os.path.join(ROOT, 'scripts', 'gen-site-pages.py')], check=True)
    print('%s, %s, is on the pages in site/. Read the diff, commit, and deploy with scripts/deploy-site.sh.' % (version, entry['nice']))


main(sys.argv[1:])
