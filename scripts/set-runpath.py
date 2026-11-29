#!/usr/bin/env python3
"""set-runpath.py NEW FILE...: rewrites an ELF64 file's DT_RUNPATH/DT_RPATH string in place (NEW must be no longer
than the old one; the rest is padded with NULs). Prints old -> new."""
import struct, sys
new = sys.argv[1].encode()
for path in sys.argv[2:]:
    b = bytearray(open(path, "rb").read())
    assert b[:4] == b"\x7fELF" and b[4] == 2 and b[5] == 1, path
    phoff, = struct.unpack_from("<Q", b, 0x20)
    phentsize, phnum = struct.unpack_from("<HH", b, 0x36)
    loads, dyn = [], None
    for i in range(phnum):
        o = phoff + i * phentsize
        ptype, _flags, off, vaddr, _pa, filesz, memsz = struct.unpack_from("<IIQQQQQ", b, o)
        if ptype == 1:
            loads.append((vaddr, off, filesz))
        elif ptype == 2:
            dyn = (off, filesz)
    tags, o = {}, dyn[0]
    while o < dyn[0] + dyn[1]:
        tag, val = struct.unpack_from("<qQ", b, o)
        if tag == 0:
            break
        tags.setdefault(tag, val)
        o += 16
    strtab = next(off + tags[5] - va for va, off, sz in loads if va <= tags[5] < va + sz)
    for tag in (29, 15):
        if tag in tags:
            s = strtab + tags[tag]
            e = b.index(0, s)
            old = bytes(b[s:e])
            assert len(new) <= len(old), f"{path}: new path longer than {old!r}"
            b[s:e] = new + b"\0" * (len(old) - len(new))
            print(f"{path}: {old.decode()} -> {new.decode()}")
    open(path, "wb").write(b)
