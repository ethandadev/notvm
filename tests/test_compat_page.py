#!/usr/bin/env python3
"""Test of the website's page /compatibility/: that the committed page and tables are what scripts/gen-compat.py
makes of docs/ today, that every row is on the page, and that the check fails when they are not. Runs no VM.

Run: python3 tests/test_compat_page.py
"""
import importlib, json, os, shutil, subprocess, sys, tempfile, unittest

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..')
sys.path.insert(0, os.path.join(ROOT, 'scripts'))
sys.dont_write_bytecode = True
compat = importlib.import_module('gen-compat')
FILES = ('scripts/gen-compat.py', 'docs/compat/systems.json', 'docs/compat/apps.json', 'docs/compatibility.md',
         'site/compatibility/index.html')


def check(root):
    return subprocess.run([sys.executable, '-B', os.path.join(root, 'scripts', 'gen-compat.py'), '--check'],
                          capture_output=True, text=True)


class CompatPage(unittest.TestCase):
    def test_committed_pages_are_up_to_date(self):
        r = check(ROOT)
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_every_row_is_listed(self):
        body = compat.site_body()
        rows = compat.load('systems') + compat.load('apps')
        with open(compat.PAGE, encoding='utf-8') as f:
            table = f.read().split('and not again:\n\n')[1].split('\n\n')[0]
        earlier = len(table.splitlines()) - 2
        self.assertGreater(earlier, 0)
        self.assertEqual(body.count('<li class="compat-item"'), len(rows) + earlier)
        for r in rows:
            self.assertIn('data-name="%s"' % compat.html.escape(r['name'].lower()), body)

    def stale(self, name, old, new):
        """The check of a copy of the project in which one thing was changed."""
        with tempfile.TemporaryDirectory() as tmp:
            for f in FILES:
                os.makedirs(os.path.join(tmp, os.path.dirname(f)), exist_ok=True)
                shutil.copy(os.path.join(ROOT, f), os.path.join(tmp, f))
            with open(os.path.join(tmp, name), encoding='utf-8') as f:
                text = f.read()
            self.assertIn(old, text)
            with open(os.path.join(tmp, name), 'w', encoding='utf-8') as f:
                f.write(text.replace(old, new, 1))
            return check(tmp)

    def test_check_fails_when_stale(self):
        first = json.dumps(compat.load('systems')[0]['did'], ensure_ascii=False)[1:-1]
        for name, old, new in (('docs/compat/systems.json', first, first + ', and more'),
                               ('docs/compatibility.md', 'the official cloud image: network', 'the cloud image: network'),
                               ('site/compatibility/index.html', 'data-state="works"', 'data-state="broken"')):
            r = self.stale(name, old, new)
            self.assertNotEqual(r.returncode, 0, name)
            self.assertIn('out of date', r.stderr)

    def test_unknown_word_stops(self):
        r = self.stale('docs/compatibility.md', '| **boots** |', '| **flies** |')
        self.assertIn('does not know', r.stderr)


if __name__ == '__main__':
    unittest.main()
