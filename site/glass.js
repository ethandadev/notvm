// Liquid glass: what is behind an element is bent near its edges, like a thick drop of glass.
// Adapted from nikdelvin/liquid-glass (https://github.com/nikdelvin/liquid-glass).
//
// MIT License
//
// Copyright (c) 2025 Nikita Stadnik
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

// Only Chromium can bend a backdrop with an SVG filter. Elsewhere the frosted look in the
// style sheet stands on its own.
const bends = navigator.userAgentData?.brands.some((b) => b.brand === 'Chromium');

// A picture saying how far to move each pixel: red moves across, green moves down, grey stays put.
function map(width, height, radius, depth) {
  const edge = (side) => Math.ceil((radius / side) * 15);
  return 'data:image/svg+xml;utf8,' + encodeURIComponent(
    `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}">
      <defs>
        <linearGradient id="Y" x1="0" x2="0" y1="${edge(height)}%" y2="${100 - edge(height)}%">
          <stop offset="0" stop-color="#0F0"/><stop offset="1" stop-color="#000"/></linearGradient>
        <linearGradient id="X" x1="${edge(width)}%" x2="${100 - edge(width)}%" y1="0" y2="0">
          <stop offset="0" stop-color="#F00"/><stop offset="1" stop-color="#000"/></linearGradient>
      </defs>
      <rect width="100%" height="100%" fill="#808080"/>
      <g filter="blur(2px)">
        <rect width="100%" height="100%" fill="#000080"/>
        <rect width="100%" height="100%" fill="url(#Y)" style="mix-blend-mode:screen"/>
        <rect width="100%" height="100%" fill="url(#X)" style="mix-blend-mode:screen"/>
        <rect x="${depth}" y="${depth}" width="${width - 2 * depth}" height="${height - 2 * depth}"
          rx="${radius}" fill="#808080" style="filter:blur(${depth}px)"/>
      </g>
    </svg>`);
}

function filter(width, height, radius, depth, strength) {
  return 'data:image/svg+xml;utf8,' + encodeURIComponent(
    `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}">
      <filter id="bend" color-interpolation-filters="sRGB">
        <feImage width="${width}" height="${height}" href="${map(width, height, radius, depth)}" result="map"/>
        <feDisplacementMap in="SourceGraphic" in2="map" scale="${strength}" xChannelSelector="R" yChannelSelector="G"/>
      </filter>
    </svg>`) + '#bend';
}

if (bends) {
  const shape = new ResizeObserver((entries) => {
    for (const { target } of entries) {
      const width = target.offsetWidth, height = target.offsetHeight;
      if (!width || !height) continue;
      const radius = Math.min(parseFloat(getComputedStyle(target).borderTopLeftRadius) || 0, height / 2, width / 2);
      const depth = Math.min(Number(target.dataset.depth || 10), height / 4);
      const blur = Number(target.dataset.blur || 2);
      target.style.backdropFilter = `blur(${blur / 2}px) url('${filter(width, height, radius, depth, Number(target.dataset.strength || 70))}') blur(${blur}px) saturate(1.5)`;
    }
  });
  for (const el of document.querySelectorAll('.glass')) shape.observe(el);
}
