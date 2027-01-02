"""Cleans a path-traced picture that was saved with few samples. Needs Pillow and NumPy.

    ./get-denoiser.sh
    python3 docs/denoise.py target/reference/forest.png forest-clean.png
"""
import ctypes
import sys
from pathlib import Path

import numpy
from PIL import Image

LIBRARIES = Path(__file__).resolve().parent.parent / "target" / "oidn"
CPU = 1
FLOAT3 = 3


def main():
    names = ["libOpenImageDenoise.so", "libOpenImageDenoise.dylib", "OpenImageDenoise.dll"]
    found = [path for name in names for path in LIBRARIES.rglob(name + "*")]
    if not found:
        sys.exit("Open Image Denoise is missing: run ./get-denoiser.sh first")
    library = ctypes.CDLL(str(found[0]), mode=ctypes.RTLD_GLOBAL)
    pointer, size, text = ctypes.c_void_p, ctypes.c_size_t, ctypes.c_char_p

    def call(name, result, *arguments):
        function = getattr(library, "oidn" + name)
        function.restype, function.argtypes = result, [kind for kind, _ in arguments]
        return function(*(value for _, value in arguments))

    picture = numpy.asarray(Image.open(sys.argv[1]).convert("RGB")).astype(numpy.float32) / 255
    high, wide, _ = picture.shape
    device = (pointer, call("NewDevice", pointer, (ctypes.c_int, CPU)))
    call("CommitDevice", None, device)
    buffer = (pointer, call("NewBuffer", pointer, device, (size, picture.nbytes)))
    data = ctypes.cast(call("GetBufferData", pointer, buffer), ctypes.POINTER(ctypes.c_float))
    pixels = numpy.ctypeslib.as_array(data, picture.shape)
    pixels[:] = picture
    denoiser = (pointer, call("NewFilter", pointer, device, (text, b"RT")))
    for name in [b"color", b"output"]:
        call("SetFilterImage", None, denoiser, (text, name), buffer, (ctypes.c_int, FLOAT3),
             (size, wide), (size, high), (size, 0), (size, 0), (size, 0))
    call("SetFilterBool", None, denoiser, (text, b"srgb"), (ctypes.c_bool, True))
    call("CommitFilter", None, denoiser)
    call("ExecuteFilter", None, denoiser)
    message = text()
    if call("GetDeviceError", ctypes.c_int, device, (ctypes.POINTER(text), ctypes.pointer(message))):
        sys.exit(message.value.decode())
    Image.fromarray((pixels.clip(0, 1) * 255 + 0.5).astype(numpy.uint8)).save(sys.argv[2])


if __name__ == "__main__":
    main()
