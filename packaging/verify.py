"""Check the unsigned NSIS and portable payload before retiring older releases."""
from pathlib import Path
import sys
from zipfile import ZipFile
from zlib import crc32


def verify(installer, portable, binary, notices, market):
    data = installer.read_bytes()
    # NSIS excludes the first 512 bytes and its trailing little-endian CRC.
    if len(data) <= 516 or crc32(data[512:-4]) != int.from_bytes(data[-4:], "little"):
        raise ValueError("NSIS checksum mismatch")
    with ZipFile(portable) as archive:
        sources = (binary, notices, market)
        if sorted(archive.namelist()) != sorted(source.name for source in sources):
            raise ValueError("Unexpected portable archive contents")
        for source in sources:
            if archive.read(source.name) != source.read_bytes():
                raise ValueError(f"Portable payload mismatch: {source.name}")


if __name__ == "__main__":
    verify(*map(Path, sys.argv[1:]))
