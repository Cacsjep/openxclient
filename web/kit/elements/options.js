// The choices of an element that offers some: ak-seg, ak-radio, ak-select, ak-menu.
// An app writes them as <option> children, or sets the `options` property.

/**
 * Reads the <option> children of an element and takes them out of it.
 * Each becomes { value, label, disabled, icon, danger }.
 */
export function readOptions(el) {
  const found = [...el.querySelectorAll(':scope > option')];
  const list = found.map((o) => ({
    value: o.getAttribute('value') ?? o.textContent.trim(),
    label: o.textContent.trim(),
    disabled: o.hasAttribute('disabled'),
    icon: o.getAttribute('icon') || '',
    danger: o.hasAttribute('danger'),
  }));
  for (const o of found) o.remove();
  return list;
}

/** A list given to the `options` property, made complete. A plain string is both value and label. */
export function cleanOptions(list) {
  return (list || []).map((o) => (typeof o === 'object' && o !== null
    ? { ...o, value: String(o.value ?? o.label ?? ''), label: String(o.label ?? o.value ?? ''), disabled: !!o.disabled, icon: o.icon || '', danger: !!o.danger }
    : { value: String(o), label: String(o), disabled: false, icon: '', danger: false }));
}

/** The next choice that is not disabled, going `step` (1 or -1) from `from`, around the ends. Returns -1 when there is none. */
export function nextEnabled(options, from, step) {
  const n = options.length;
  for (let i = 1; i <= n; i++) {
    const at = (((from + step * i) % n) + n) % n;
    if (!options[at].disabled) return at;
  }
  return -1;
}
