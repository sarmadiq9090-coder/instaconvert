// Shared app state and a tiny event bus. Features talk through these events:
//   "doc"      (doc, id)       a document was opened or changed
//   "view"     (name)          a view was shown
//   "settings" (settings)      settings changed
//   "cell-focus" ({table,row,col}) linked selection between the page and the table
export const state = { info: null, settings: null, doc: null, docId: null, view: "home", mode: "fast" };
const handlers = {};
export function on(ev, fn) { (handlers[ev] ||= []).push(fn); }
export function emit(ev, ...args) { for (const fn of handlers[ev] || []) { try { fn(...args); } catch (e) { console.error(e); } } }
