"""Template registry: every module in this folder that defines DOC_TYPE, PHASE, LANGS and
build(rng, lang) is discovered automatically. Phase 2 adds files here; nothing else changes.

build() returns a document block tree (shared by the line-crop generator and the page/layout
generator):
  {"doc_type", "lang", "dir": "rtl"|"ltr", "blocks": [block, ...]}
  block = {"type": header|title|field|paragraph|list|table|signature|footer,
           "align": start|center|end, "lines": [{"text", "kind"}]}            (non-table)
        | {"type": "table", "bordered": bool, "cols": [kind...], "header": [cell], "rows": [[cell]]}
  cell/line kind: text | amount | date | serial | ref | field | mixed
"""
import importlib, pkgutil

def line(text, kind="text"):
    return {"text": text, "kind": kind}


def block(type_, lines, align="start"):
    return {"type": type_, "align": align, "lines": lines}


TEMPLATES = {}
for _m in pkgutil.iter_modules(__path__):
    if _m.name.startswith("_"):
        continue
    mod = importlib.import_module(f"{__name__}.{_m.name}")
    if all(hasattr(mod, a) for a in ("DOC_TYPE", "PHASE", "LANGS", "build")):
        TEMPLATES[mod.DOC_TYPE] = mod
