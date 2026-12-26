#!/usr/bin/env python3
"""Write the tables of docs/compatibility.md from docs/compat/systems.json and docs/compat/apps.json.

    python3 scripts/gen-compat.py            write them
    python3 scripts/gen-compat.py --check    only say whether they are up to date (exit 1 if not)

Only what stands between the "compat:NAME" and "/compat:NAME" comments is replaced; the rest is written by hand.
"""
import json, os, sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
PAGE = os.path.join(ROOT, 'docs', 'compatibility.md')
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


def main():
    with open(PAGE, encoding='utf-8') as f:
        old = page = f.read()
    for name, make in (('systems', systems), ('problems', problems), ('apps', apps)):
        start, end = f'<!-- compat:{name} -->\n', f'<!-- /compat:{name} -->'
        if page.count(start) != 1 or page.count(end) != 1:
            sys.exit(f'{PAGE}: "{start.strip()}" and "{end}" must each be there once')
        before, rest = page.split(start)
        page = before + start + make() + '\n' + end + rest.split(end)[1]
    if '--check' in sys.argv[1:]:
        if page != old:
            sys.exit('docs/compatibility.md is out of date: run python3 scripts/gen-compat.py')
    elif page != old:
        with open(PAGE, 'w', encoding='utf-8') as f:
            f.write(page)


if __name__ == '__main__':
    main()
