// Tabs: each button shows its own screenshot or chart.
for (const list of document.querySelectorAll('[role="tablist"]')) {
  const tabs = [...list.children];
  const choose = (tab) => {
    for (const other of tabs) {
      other.setAttribute('aria-selected', other === tab);
      other.tabIndex = other === tab ? 0 : -1;
      if (other.dataset.chart) document.getElementById(other.dataset.chart).hidden = other !== tab;
    }
    if (tab.dataset.shot) Object.assign(document.getElementById('shot'), { src: 'img/' + tab.dataset.shot, alt: tab.dataset.alt });
  };
  for (const tab of tabs) tab.addEventListener('click', () => choose(tab));
  list.addEventListener('keydown', (event) => {
    const step = { ArrowRight: 1, ArrowLeft: -1 }[event.key];
    if (!step) return;
    const next = tabs[(tabs.indexOf(document.activeElement) + step + tabs.length) % tabs.length];
    next.focus();
    choose(next);
  });
  choose(tabs[0]);
}

// Picking a laptop changes what the machine says it is, and shows the machine's view.
const model = document.getElementById('model');
model.addEventListener('change', () => {
  document.getElementById('computer').textContent = model.value;
  document.getElementById('inside').checked = true;
});
