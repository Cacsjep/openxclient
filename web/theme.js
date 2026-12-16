// Sets the kept theme before the page is drawn, so a light page does not flash dark first.
// What the browser kept under the names of before the product was renamed: the theme and the
// remembered user name are carried over once, the rest (widths, last tabs) is dropped.
try {
  for (const [old, now] of [['commander.theme', 'oxc.theme'], ['mc.user', 'oxc.user']]) {
    const kept = localStorage.getItem(old);
    if (kept !== null && localStorage.getItem(now) === null) localStorage.setItem(now, kept);
  }
  for (const key of Object.keys(localStorage)) if (key === 'mc.user' || key.startsWith('commander.')) localStorage.removeItem(key);
} catch (e) { /* nothing kept */ }
try { if (localStorage.getItem('oxc.theme') === 'light') document.documentElement.dataset.theme = 'light'; } catch (e) { /* nothing kept */ }
// The colour of the window frame of the installed app follows the theme (dark is in the page itself).
try { if (document.documentElement.dataset.theme === 'light') document.querySelector('meta[name="theme-color"]')?.setAttribute('content', '#e9e9ee'); } catch (e) { /* stays dark */ }
