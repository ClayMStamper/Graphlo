// Loads after fake-google.js: goes through the connect dialog and opens a doc.
window.connect = async name => {
  const wait = ms => new Promise(r => setTimeout(r, ms));
  const press = (sel, text) => [...document.querySelectorAll(sel)].find(b => b.innerText.includes(text)).click();
  press('button', 'Connect Google Docs');
  await wait(300);
  const inputs = document.querySelectorAll('dialog input');
  for (const i of [inputs[0], inputs[1]]) { i.value = 'fake'; i.dispatchEvent(new Event('input', { bubbles: true })); }
  inputs[3].click();
  document.querySelector('dialog .primary').click();
  await wait(1200);
  if (name) press('dialog .results button', name);
  await wait(1200);
  return document.querySelector('.tree').innerText;
};
