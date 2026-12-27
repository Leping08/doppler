"""Compiles the shaders that `cargo run -p doppler-shaders` translated, with the compiler that comes with Windows.

Run it on Windows, from anywhere: python tools/shaders/compile.py
It needs only Python. It makes the .dxbc files that shaders.json names, says how long each took, and stops at one
that doesn't compile or that reads from other registers than Rune gives it, which would draw nonsense without an error.
"""

import ctypes
import json
import struct
import sys
import time
from ctypes import POINTER, WINFUNCTYPE, byref, c_char_p, c_long, c_size_t, c_uint, c_ulong, c_void_p
from pathlib import Path

FOLDER = Path(__file__).resolve().parents[2] / "assets/windows/shaders"
# The level Rune asks for when it has Windows compile a shader as it's first used.
LEVEL_3 = 1 << 15
# How Direct3D numbers what a shader reads, and the letter each kind's registers go by.
LETTERS = {0: "b", 2: "t", 3: "s", 5: "t", 7: "t"}

library = ctypes.WinDLL(r"C:\Windows\System32\d3dcompiler_47.dll")
library.D3DCompile.restype = c_long
library.D3DCompile.argtypes = [c_char_p, c_size_t, c_char_p, c_void_p, c_void_p, c_char_p, c_char_p, c_uint, c_uint, POINTER(c_void_p), POINTER(c_void_p)]


def take(blob):
    """The bytes of one of Direct3D's buffers, which is let go of."""
    if not blob:
        return b""
    calls = ctypes.cast(ctypes.cast(blob, POINTER(c_void_p))[0], POINTER(c_void_p))
    start, size = WINFUNCTYPE(c_void_p, c_void_p)(calls[3])(blob), WINFUNCTYPE(c_size_t, c_void_p)(calls[4])(blob)
    data = ctypes.string_at(start, size)
    WINFUNCTYPE(c_ulong, c_void_p)(calls[2])(blob)
    return data


def compiled(source, entry_point, profile):
    code, errors = c_void_p(), c_void_p()
    failed = library.D3DCompile(source, len(source), None, None, None, entry_point.encode(), profile.encode(), LEVEL_3, 0, byref(code), byref(errors))
    code, errors = take(code), take(errors).decode(errors="replace").strip("\0\n")
    if failed:
        sys.exit(f"{entry_point} doesn't compile:\n{errors}")
    return code


def registers(code):
    """What a compiled shader reads, by name. The compiler leaves out what it found no use for."""
    [count] = struct.unpack_from("<I", code, 28)
    for at in struct.unpack_from(f"<{count}I", code, 32):
        if code[at : at + 4] != b"RDEF":
            continue
        chunk = code[at + 8 :]
        count, first = struct.unpack_from("<II", chunk, 8)
        found = {}
        for i in range(count):
            name, kind, _, _, _, register, many, _, space, _ = struct.unpack_from("<10I", chunk, first + i * 40)
            found[chunk[name : chunk.index(b"\0", name)].decode()] = (f"{LETTERS.get(kind, '?')}{register}", space, many)
        return found
    sys.exit("A compiled shader doesn't say what it reads")


for shader in json.loads((FOLDER / "shaders.json").read_text(encoding="utf-8")):
    start = time.perf_counter()
    code = compiled((FOLDER / shader["hlsl"]).read_bytes(), shader["entry_point"], shader["profile"])
    took = (time.perf_counter() - start) * 1000
    given = {r["name"]: (r["register"], r["space"], r["count"]) for r in shader["registers"]}
    for name, place in registers(code).items():
        if given.get(name) != place:
            sys.exit(f"{shader['hlsl']} reads {name} from {place}, and Rune gives it {given.get(name)}")
    (FOLDER / shader["dxbc"]).write_bytes(code)
    print(f"{shader['dxbc']}  {took:.0f} ms", flush=True)
