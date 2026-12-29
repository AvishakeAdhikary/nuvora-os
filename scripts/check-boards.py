#!/usr/bin/env python3
"""Check every folder of board/ without building anything: check-boards.py [BOARD...]

Finds what is missing or contradicts itself before a build of many minutes does. With --links it also asks whether
each pinned package can still be downloaded.
"""
import pathlib, re, shlex, sys, urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent
LINKS = "--links" in sys.argv
NEEDED = "BOARD BOARD_NAME ARCH START LAYERS SNAPSHOT SUITE SOURCE_DATE_EPOCH FIRST_PART_MIB CONFIG_MIB BOOT_MIB ROOT_MIB DATA_MIB DISK_GUID CONFIG_PARTUUID BOOT_PARTUUID ROOT_A_PARTUUID ROOT_B_PARTUUID DATA_PARTUUID".split()
BY_START = {
    "extlinux": "KERNEL DTB DT_COMPATIBLE UBOOT_DIR OVERLAYS_BUILT IDBLOADER_SECTOR UBOOT_SECTOR VENDOR_PACKAGES".split(),
    "grub": "EFI_ARCH EFI_MIB EFI_PARTUUID".split(),
    "pi": "KERNEL START_MIB START_A_PARTUUID START_B_PARTUUID VENDOR_PACKAGES".split(),
}
# The programs find their partitions by these ids, so they are the same everywhere.
IDS = {"CONFIG": "1", "BOOT": "2", "START_A": "5", "START_B": "6", "ROOT_A": "a", "ROOT_B": "b", "DATA": "d", "EFI": "e"}
bad = 0
reached = set()


def fail(board, text):
    global bad
    bad += 1
    print(f"FAIL  {board}: {text}")


def env(f):
    out = {}
    for line in f.read_text(encoding="utf-8").splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        m = re.fullmatch(r"([A-Z][A-Z0-9_]*)=(.*)", line)
        if not m:
            raise ValueError(f"not a plain KEY=value line: {line}")
        words = shlex.split(m[2])
        if len(words) > 1 or re.search(r"[$`]", m[2]):
            raise ValueError(f"needs quotes, or is not a plain value: {line}")
        out[m[1]] = words[0] if words else ""
    return out


def check(d):
    name, before = d.name, bad
    try:
        e = env(d / "board.env")
    except (OSError, ValueError) as err:
        return fail(name, err)
    start = e.get("START")
    if start not in BY_START:
        return fail(name, f"START is {start}, but only {', '.join(BY_START)} exist")
    for k in NEEDED + BY_START[start]:
        if not e.get(k):
            fail(name, f"{k} is missing in board.env")
    if e.get("BOARD") != name:
        fail(name, "BOARD is not the name of the folder")
    if e.get("ARCH") not in ("arm64", "amd64"):
        fail(name, "ARCH has to be arm64 or amd64; apps exist for these two")
    for k, part in IDS.items():
        if f"{k}_PARTUUID" in e and e[f"{k}_PARTUUID"] != f"4e55564f-5241-4f53-8000-{part:0>12}":
            fail(name, f"{k}_PARTUUID is not the id that the programs look for")
    if int(e.get("BOOT_MIB", 0)) < 384 or int(e.get("ROOT_MIB", 0)) < 2048:
        fail(name, "BOOT_MIB needs 384 and ROOT_MIB 2048 at least")
    if start == "extlinux":
        # The loader lies in front of the first partition.
        if int(e["UBOOT_SECTOR"]) >= int(e["FIRST_PART_MIB"]) * 2048:
            fail(name, "U-Boot would lie inside the first partition")
    if bool(e.get("PANEL_BUS")) != bool(e.get("PANEL_OVERLAY")):
        fail(name, "PANEL_BUS and PANEL_OVERLAY belong together")
    layers = e.get("LAYERS", "").split()
    for l in layers:
        if not (ROOT / "board/layers" / l).is_dir():
            fail(name, f"there is no layer {l}")
    if ("uefi" in layers) != (start == "grub") or ("card" in layers) == (start == "grub"):
        fail(name, "machines with UEFI use the layer uefi, all others the layer card")
    for f in ("cmdline", "vendor.lock", "packages.txt"):
        if not (d / f).is_file():
            fail(name, f"{f} is missing")
    cmd = (d / "cmdline").read_text().split() if (d / "cmdline").is_file() else []
    for w in ("rootwait", "rw", "psi=1", "apparmor=1"):
        if w not in cmd:
            fail(name, f"cmdline has no {w}")
    if not any(w.startswith("panic=") for w in cmd):
        fail(name, "cmdline has no panic=: a system that stops early would never go back to the version before")
    if any(re.match(r"(root|nuvora\.\w+)=", w) for w in cmd):
        fail(name, "cmdline must not name a root or a slot; boot-config adds them")
    pinned = {}
    licences = (ROOT / "THIRD_PARTY.md").read_text(encoding="utf-8")
    for line in (d / "vendor.lock").read_text().splitlines() if (d / "vendor.lock").is_file() else []:
        if not line or line.startswith("#"):
            continue
        w = line.split(" ")
        if len(w) != 5 or not re.fullmatch(r"[0-9a-f]{64}", w[2]) or not w[4].startswith("https://"):
            fail(name, f"vendor.lock needs `name version sha256 licence https-url`: {line[:60]}")
            continue
        pinned[w[0]] = w
        if w[0] not in licences:
            fail(name, f"{w[0]} is not in THIRD_PARTY.md")
        if LINKS and w[4] not in reached:
            try:
                with urllib.request.urlopen(urllib.request.Request(w[4], method="HEAD", headers={"User-Agent": "check-boards"}), timeout=30):
                    reached.add(w[4])
            except OSError as err:
                fail(name, f"{w[0]} cannot be downloaded: {err}")
    for k in ("VENDOR_PACKAGES", "VENDOR_FILES"):
        for p in e.get(k, "").split():
            if p not in pinned:
                fail(name, f"{k} names {p}, which vendor.lock does not pin")
    for p in {"extlinux": ["u-boot", "radxa-overlays", "linux-headers"], "pi": ["raspi-firmware"]}.get(start, []):
        if p not in pinned:
            fail(name, f"vendor.lock has to pin {p}")
    if f"| `{name}` |" not in (ROOT / "docs/PORTING.md").read_text(encoding="utf-8"):
        fail(name, "docs/PORTING.md does not list it")
    if f"board: {name}," not in (ROOT / ".github/workflows/image.yml").read_text(encoding="utf-8"):
        fail(name, "the workflow does not build it")
    if bad == before:
        print(f"PASS  {name}: {e['BOARD_NAME']}, {e['ARCH']}, starts with {start}")


names = [a for a in sys.argv[1:] if not a.startswith("-")]
for d in [ROOT / "board" / n for n in names] if names else sorted(f.parent for f in (ROOT / "board").glob("*/board.env")):
    check(d)
sys.exit(bad > 0)
