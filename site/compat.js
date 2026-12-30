// The filter of /compatibility/. The page holds the whole list; this only hides what does not match.
const form = document.querySelector('.compat-filter');
const items = [...document.querySelectorAll('.compat-item')];
const parts = [...document.querySelectorAll('.compat-group, .compat-part')];
const count = form.querySelector('.compat-count');
const none = document.querySelector('.compat-none');

function filter() {
  const name = form.elements.name.value.trim().toLowerCase();
  const state = form.elements.state.value;
  let shown = 0;
  for (const item of items) {
    item.hidden = !(item.dataset.name.includes(name) && (!state || item.dataset.state === state));
    if (!item.hidden) shown++;
  }
  // A heading with nothing under it goes too.
  for (const part of parts) part.hidden = !part.querySelector('.compat-item:not([hidden])');
  none.hidden = shown > 0;
  const text = name || state ? `${shown} of ${items.length} shown` : `${items.length} in the list`;
  if (count.textContent !== text) count.textContent = text;
}

form.addEventListener('input', filter);
form.addEventListener('change', filter);
form.addEventListener('submit', (e) => e.preventDefault());
form.hidden = false;
filter(); // the browser may have kept what was typed before
