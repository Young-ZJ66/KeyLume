"""Pack PNG icons into a multi-resolution Windows .ico file."""
import json
import struct
import sys
from pathlib import Path


def pack(entries, out_path: Path):
    blobs = []
    for entry in entries:
        size = int(entry["Size"])
        data = Path(entry["Path"]).read_bytes()
        blobs.append((size, data))
    blobs.sort(key=lambda item: item[0])

    header = struct.pack("<HHH", 0, 1, len(blobs))
    directory = b""
    offset = 6 + 16 * len(blobs)
    payload = b""
    for size, data in blobs:
        width = 0 if size >= 256 else size
        height = 0 if size >= 256 else size
        directory += struct.pack(
            "<BBBBHHII", width, height, 0, 0, 1, 32, len(data), offset
        )
        offset += len(data)
        payload += data

    out_path.write_bytes(header + directory + payload)


def main():
    if len(sys.argv) < 3:
        raise SystemExit("usage: pack_icons.py <normal.json> <paused.json> <out_dir>")
    normal_json, paused_json, out_dir = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
    out_dir.mkdir(parents=True, exist_ok=True)
    pack(json.loads(normal_json.read_text(encoding="utf-8-sig")), out_dir / "smartkey.ico")
    pack(json.loads(paused_json.read_text(encoding="utf-8-sig")), out_dir / "smartkey-paused.ico")


if __name__ == "__main__":
    main()
