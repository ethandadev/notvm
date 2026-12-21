#!/bin/sh
# Put the website together in build/site, and with a destination (user@host) copy it there.
# Everything under site/ ships as it is: the pages, their images, the icons, robots.txt, sitemap.xml,
# the feed, the manifest and the Google verification file. Sources for the images are in docs/images.
set -eu
cd "$(dirname "$0")/.."
rm -rf build/site
mkdir -p build/site
cp -R site/. build/site/
find build/site -name .DS_Store -delete
if [ $# -gt 0 ]; then
  rsync -az --delete build/site/ "$1:${SITE_ROOT:-/var/www/notvm}/"
fi
