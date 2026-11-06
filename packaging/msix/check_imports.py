#!/usr/bin/env python3
"""What the package's binaries need from outside the package, read from their PE import tables.

    python3 packaging/msix/check_imports.py LAYOUT_DIR       check a layout against imports-allowed.json
    python3 packaging/msix/check_imports.py --list FILE...   print each binary's DLL imports

A clean Windows has the system DLLs and nothing else. A new import that is not a system DLL (a
compiler runtime, say) is exactly what works on a developer's PC and fails on the customer's, so
make_layout.py runs this on every layout and stops on anything imports-allowed.json does not name.
Standard library only: it runs on CI's runner and needs no Visual Studio.
"""
import argparse
import json
import os
import struct
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ALLOWED = os.path.join(HERE, "imports-allowed.json")


class NotPe(ValueError):
    pass


def _headers(data):
    """Sections as (rva, size, raw offset), data directories as (rva, size), thunk size, linker version."""
    if data[:2] != b"MZ" or len(data) < 64:
        raise NotPe("not a Windows binary")
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    if data[pe:pe + 4] != b"PE\0\0":
        raise NotPe("no PE header")
    nsec, = struct.unpack_from("<H", data, pe + 6)
    optsize, = struct.unpack_from("<H", data, pe + 20)
    opt = pe + 24
    magic, = struct.unpack_from("<H", data, opt)
    if magic == 0x20B:
        ndir_at, dirs_at, thunk = opt + 108, opt + 112, 8
    elif magic == 0x10B:
        ndir_at, dirs_at, thunk = opt + 92, opt + 96, 4
    else:
        raise NotPe(f"unknown optional header {magic:#x}")
    ndir, = struct.unpack_from("<I", data, ndir_at)
    dirs = [struct.unpack_from("<II", data, dirs_at + 8 * i) for i in range(min(ndir, 16))]
    sections = []
    at = opt + optsize
    for i in range(nsec):
        vsize, va, rsize, raw = struct.unpack_from("<IIII", data, at + 40 * i + 8)
        sections.append((va, max(vsize, rsize), raw))
    return sections, dirs, thunk, f"{data[opt + 2]}.{data[opt + 3]}"


def _rva(sections, rva):
    for va, size, raw in sections:
        if va <= rva < va + size:
            return rva - va + raw
    raise NotPe(f"address {rva:#x} is in no section")


def _cstr(data, at):
    end = data.index(b"\0", at)
    return data[at:end].decode("ascii", "replace")


def _thunks(data, sections, rva, thunk):
    """Function names of one import thunk list; ordinals as '#n'."""
    names = []
    at = _rva(sections, rva)
    high = 1 << (thunk * 8 - 1)
    fmt = "<Q" if thunk == 8 else "<I"
    while True:
        v, = struct.unpack_from(fmt, data, at)
        if v == 0:
            return names
        names.append(f"#{v & 0xFFFF}" if v & high else _cstr(data, _rva(sections, v & 0x7FFFFFFF) + 2))
        at += thunk


def imports(path):
    """{dll name lower-cased: set of function names}, ordinary and delay-loaded imports together:
    a delay-loaded DLL missing on a clean PC fails just the same, only later."""
    with open(path, "rb") as f:
        data = f.read()
    sections, dirs, thunk, _ = _headers(data)
    out = {}
    if len(dirs) > 1 and dirs[1][0]:
        at = _rva(sections, dirs[1][0])
        while True:
            ilt, _, _, name, iat = struct.unpack_from("<IIIII", data, at)
            if name == 0:
                break
            out.setdefault(_cstr(data, _rva(sections, name)).lower(), set()).update(_thunks(data, sections, ilt or iat, thunk))
            at += 20
    if len(dirs) > 13 and dirs[13][0]:
        at = _rva(sections, dirs[13][0])
        while True:
            _, name, _, _, _, int_rva = struct.unpack_from("<IIIIII", data, at)
            if name == 0:
                break
            out.setdefault(_cstr(data, _rva(sections, name)).lower(), set()).update(_thunks(data, sections, int_rva, thunk))
            at += 32
    return out


def linker(path):
    """The linker version in the optional header, as "14.40"."""
    with open(path, "rb") as f:
        return _headers(f.read())[3]


def load_allowed(path=ALLOWED):
    with open(path, encoding="utf-8") as f:
        a = json.load(f)
    return {k: v for k, v in a.items() if not k.startswith("_")}


def is_allowed(dll, binary, allowed):
    """A system DLL (by name, or the api-ms-win-*/ext-ms-win-* API sets, which the OS resolves),
    or one this binary alone was allowed to import."""
    if dll.startswith(("api-ms-win-", "ext-ms-win-")) or dll in allowed["system"]:
        return True
    return dll in allowed["per_binary"].get(binary, {})


def _version(v):
    return tuple(int(p) for p in v.split("."))


def binaries(layout):
    """Every PE file of a layout, as forward-slash paths relative to it."""
    found = []
    for root, _, files in os.walk(layout):
        for f in files:
            p = os.path.join(root, f)
            with open(p, "rb") as h:
                if h.read(2) == b"MZ":
                    found.append(os.path.relpath(p, layout).replace(os.sep, "/"))
    return sorted(found)


def check_layout(layout, allowed=None):
    """Everything wrong with `layout`'s imports, as sentences. Empty when it is clean."""
    allowed = allowed or load_allowed()
    wrong = []
    bins = binaries(layout)
    for b in allowed["per_binary"]:
        if b not in bins:
            wrong.append(f"{b}: imports-allowed.json names it but the layout has no such binary")
    for b in bins:
        got = imports(os.path.join(layout, *b.split("/")))
        for dll in sorted(got):
            if not is_allowed(dll, b, allowed):
                wrong.append(f"{b} imports {dll}, which is not a system DLL and not in imports-allowed.json: a clean PC may not have it")
        for dll in allowed["per_binary"].get(b, {}):
            if dll not in got:
                wrong.append(f"{b} no longer imports {dll}: remove it from imports-allowed.json")
        limit = allowed["max_linker"].get(b)
        if limit:
            have = linker(os.path.join(layout, *b.split("/")))
            if _version(have) > _version(limit):
                wrong.append(f"{b} was linked by {have}, newer than {limit}: the runtime must be at least that new, so raise MinVersion in AppxManifest.xml and max_linker in imports-allowed.json together")
    return wrong


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--list", action="store_true", help="print the imports of the given files")
    ap.add_argument("paths", nargs="+")
    args = ap.parse_args(argv)
    if args.list:
        for p in args.paths:
            print(p)
            for dll, names in sorted(imports(p).items()):
                print(f"  {dll} ({len(names)})")
        return 0
    wrong = check_layout(args.paths[0])
    for w in wrong:
        print(f"::error::{w}")
    if wrong:
        return 1
    print(f"imports: {len(binaries(args.paths[0]))} binaries, nothing new outside the system")
    return 0


if __name__ == "__main__":
    sys.exit(main())
