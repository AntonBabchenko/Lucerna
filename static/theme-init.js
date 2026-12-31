// Dress <html> before the first paint from what the last session recorded: the
// .dark class (falling through to the OS setting when the preference is 'system'
// or absent) and the style — its attributes and, for an imported one, its
// tokens. src/lib/theme/paint.ts does the same from then on and writes the
// `style` record; tests/theme-paint.test.ts holds the two together.
//
// Loaded as a separate <script src> rather than inline so the production CSP can
// require script-src 'self'. The tag is synchronous (no defer/async) so this
// runs before first paint. Each half has its own try/catch because private-mode
// browsers can throw on localStorage access, and a bad style record must not
// cost the user their dark mode.
(function () {
  // Lucerna's default look, for a start with no record: DEFAULT_STYLE and its
  // shape in src/lib/theme/styles.ts (same test).
  var DEFAULT = {
    value: 'daynight',
    shape: { corners: 'square', buttons: 'raised', heading_font: 'pixel' },
    tokens: null,
  };
  var root = document.documentElement;
  var dark = false;
  try {
    var pref = localStorage.getItem('theme') || 'system';
    dark =
      pref === 'dark' ||
      (pref === 'system' &&
        window.matchMedia('(prefers-color-scheme: dark)').matches);
    if (dark) root.classList.add('dark');
  } catch (_) {}
  function dress(style) {
    var tokens = (style.tokens && style.tokens[dark ? 'dark' : 'light']) || {};
    root.dataset.corners = style.shape.corners;
    root.dataset.buttons = style.shape.buttons;
    root.dataset.headingFont = style.shape.heading_font;
    root.dataset.style = style.value;
    for (var name in tokens) root.style.setProperty(name, tokens[name]);
  }
  try {
    dress(JSON.parse(localStorage.getItem('style')) || DEFAULT);
  } catch (_) {
    dress(DEFAULT);
  }
})();
