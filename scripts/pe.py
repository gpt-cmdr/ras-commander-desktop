"""Check imports against Windows itself, even on a PC with Visual Studio."""

import struct

WINDOWS = set("""
advapi32 bcrypt bcryptprimitives combase comdlg32 crypt32 dbghelp dwmapi dxgi
gdi32 imm32 kernel32 msvcrt ntdll ole32 oleaut32 opengl32 pdh powrprof psapi
rpcrt4 secur32 setupapi shcore shell32 shlwapi ucrtbase uiautomationcore
user32 userenv uxtheme version winmm ws2_32
""".split())
WINDOWS.update(("api-ms-win-core-synch-l1-2-0", "api-ms-win-core-winrt-l1-1-0"))
WINDOWS.update(f"api-ms-win-crt-{part}-l1-1-0" for part in
               "convert environment filesystem heap locale math multibyte private process runtime stdio string time utility".split())


def imports(path):
    data = path.read_bytes()

    def read(fmt, offset):
        return struct.unpack_from("<" + fmt, data, offset)

    pe, = read("I", 60)
    signature, machine, count, size, magic = read("4sHH12xH2xH", pe)
    if data[:2] != b"MZ" or (signature, machine, magic) != (b"PE\0\0", 0x8664, 0x20B):
        raise ValueError(f"{path.name} is not a Windows x64 program.")
    optional = pe + 24
    sections = [read("IIII", optional + size + 40 * i + 8) for i in range(count)]

    def offset(rva):
        for _, start, length, raw in sections:
            if start <= rva < start + length:
                return raw + rva - start
        raise ValueError(f"{path.name} has a broken import table.")

    # PE32+ data directories for ordinary and delay-loaded DLLs.
    directories, = read("I", optional + 108)
    for index, stride, field in [(1, 20, 12), (13, 32, 4)]:
        if directories <= index:
            continue
        rva, length = read("II", optional + 112 + index * 8)
        if rva:
            for pos in range(0, length, stride):
                name, = read("I", offset(rva + pos) + field)
                if not name:
                    break
                start = offset(name)
                yield data[start:data.index(b"\0", start)].decode("ascii").lower()


def check_dlls(folder):
    files = {p.name.lower(): p for p in folder.iterdir() if p.is_file()}
    for name, path in files.items():
        if name.endswith((".exe", ".dll")):
            for dll in imports(path):
                if dll in files or (dll.endswith(".dll") and dll[:-4] in WINDOWS):
                    continue
                raise ValueError(f"{path.name} needs {dll} beside it.")
