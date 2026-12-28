// GUI log DOM cap: the maximum line count and the pure overflow helper
// shared by every app.js append path. DOM-free and importable directly from
// node --test, so the app-wide cap does not depend on the batch feature
// module (an import resolution failure there must not take down startup).

/** Maximum log lines kept in the GUI log DOM (oldest lines are trimmed first). */
export const LOG_DOM_MAX_LINES = 2000;

/**
 * Cap discipline for the GUI log DOM, shared by all app.js append paths.
 * Pure: given the current children (oldest first; any array-like, e.g. a live
 * HTMLCollection) and the maximum number of lines to keep, returns the leading
 * children that must be removed. Never mutates the input. An invalid limit
 * falls back to 0 so a broken constant can never unbind the DOM size.
 */
export function collectLogOverflow(children, maxLines) {
  const total =
    children && typeof children.length === "number" ? children.length : 0;
  const limit = Number.isFinite(maxLines)
    ? Math.max(0, Math.floor(maxLines))
    : 0;
  const overflow = total - limit;
  if (overflow <= 0) return [];
  return Array.prototype.slice.call(children, 0, overflow);
}
