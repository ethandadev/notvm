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

// A picture saying how far to move each pixel: red is across, green is down, 128 is not at
// all. Only a band along the rim moves, more the nearer the edge, like the curved side of a
// thick pane. It is worked out pixel by pixel so the curve is smooth and follows the corners.
function map(width, height, radius, bezel) {
  const canvas = document.createElement('canvas');
  canvas.width = width;
  canvas.height = height;
  const pen = canvas.getContext('2d');
  const image = pen.createImageData(width, height);
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      // Distance inside the rounded rectangle, and which way its edge faces from here.
      const px = x + 0.5 - width / 2, py = y + 0.5 - height / 2;
      const qx = Math.abs(px) - (width / 2 - radius), qy = Math.abs(py) - (height / 2 - radius);
      let inside, nx = 0, ny = 0;
      if (qx > 0 && qy > 0) {
        const length = Math.hypot(qx, qy);
        inside = radius - length;
        nx = qx / length;
        ny = qy / length;
      } else {
        inside = radius - Math.max(qx, qy);
        if (qx > qy) nx = 1; else ny = 1;
      }
      const t = Math.min(1, Math.max(0, inside / bezel));
      const bend = (1 - t) ** 2.4;
      const i = (y * width + x) * 4;
      image.data[i] = 128 - Math.sign(px) * nx * bend * 127;
      image.data[i + 1] = 128 - Math.sign(py) * ny * bend * 127;
      image.data[i + 2] = 128;
      image.data[i + 3] = 255;
    }
  }
  pen.putImageData(image, 0, 0);
  return canvas.toDataURL();
}

function filter(width, height, radius, bezel, strength) {
  return 'data:image/svg+xml;utf8,' + encodeURIComponent(
    `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}">
      <filter id="bend" x="0" y="0" width="${width}" height="${height}" filterUnits="userSpaceOnUse" color-interpolation-filters="sRGB">
        <feImage x="0" y="0" width="${width}" height="${height}" href="${map(width, height, radius, bezel)}" result="map"/>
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
      const bezel = Math.min(Number(target.dataset.bezel || 16), height / 2);
      const blur = Number(target.dataset.blur || 3);
      const bend = filter(width, height, radius, bezel, Number(target.dataset.strength || 36));
      // Frost first, then bend: bending already soft pixels leaves no jagged edges.
      target.style.backdropFilter = `blur(${blur}px) url('${bend}') blur(0.4px) saturate(1.6)`;
    }
  });
  for (const el of document.querySelectorAll('.glass')) shape.observe(el);
}
