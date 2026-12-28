// Going to a page from anywhere, without the views knowing the shell.
let handler = () => {};

/** The shell says how a page is opened. */
export function onGo(fn) {
  handler = fn;
}

/** Opens the page of a key ("overview", "role:<id>", "work:<id>", ...). `options.tab` picks a tab of the role editor. */
export function go(key, options = {}) {
  handler(key, options);
}

let renamer = () => {};

/** The shell says how the page that shows gets another key. */
export function onRekey(fn) {
  renamer = fn;
}

/** The page that shows is another one now without being drawn anew (a new rule that was saved). */
export function rekey(key) {
  renamer(key);
}

let viewer = () => {};

/** The shell says how the Viewing mode is opened. */
export function onView(fn) {
  viewer = fn;
}

/** Opens the Viewing mode with something in it: "cam/<id>", "xview/<id>", "group/<id>"; add "/archive" for recordings. */
export function view(target = '') {
  viewer(target);
}
