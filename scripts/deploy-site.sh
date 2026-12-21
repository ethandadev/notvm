#!/bin/sh
# Put the website together in build/site, and with a destination (user@host) copy it there.
set -eu
cd "$(dirname "$0")/.."
rm -rf build/site
mkdir -p build/site/img
cp site/index.html site/style.css site/app.js site/glass.js site/story.js build/site/
cp site/googlecb03e357686eec08.html build/site/
cp docs/images/icon.png docs/images/app.png docs/images/linux-desktop.jpg docs/images/windows-desktop.jpg build/site/img/
if [ $# -gt 0 ]; then
  rsync -az --delete build/site/ "$1:${SITE_ROOT:-/var/www/notvm}/"
fi
