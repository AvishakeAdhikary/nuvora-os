# Working on NuvoraOS

NuvoraOS is a Debian-based home-server operating system for the Radxa ZERO 3E (RK3566, ARM64), for ordinary PCs with UEFI (x86-64) and for other ARM64 boards. Each has a folder in `board/` and an image of its own; [docs/PORTING.md](docs/PORTING.md) lists them and says how to add one. Start with [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and [docs/STATUS.md](docs/STATUS.md).

## Rules

1. Work from official sources only. The reference image of the ZERO 3E is Radxa's `rsdk-b1`; its address and checksum are in [docs/INITIAL_AUDIT.md](docs/INITIAL_AUDIT.md). Mount it read-only.
2. Never flash, format, repartition or erase anything without the owner's explicit approval.
3. Never claim hardware works without a test on the board or machine itself. Use the labels below.
4. Never invent benchmark results, build results or sensor values.
5. Never add emulation (PRoot, Android layers, programs for another processor). Each image is built on a machine with the same processor type and holds only programs for it. Virtual machines are for tests only (`tests/image/vm.py`).
6. Never make Docker or another container daemon mandatory.
7. Never commit passwords, tokens or private keys, and never ship a default password.
8. Never remove a driver, library or firmware file without knowing what uses it.
9. Never replace the vendor kernel without benchmarking the replacement.
10. Never drop a HomeDroid feature silently. Update `docs/data/feature_status.psv`.
11. Never present an unfinished feature as working. Hide it or mark it.
12. Pin every download by version and SHA-256, and record its licence in `THIRD_PARTY.md`.
13. Updates must never write to the `data` partition's user content.
14. Keep the build working after every commit.
15. After a build of a new version has succeeded and its checksums match, remove the older images with `scripts/clean-images.sh`. It keeps the newest version and every file it does not know. Never delete images by hand, and never while the newest one is unchecked.

## Labels

| Label | Meaning |
|---|---|
| VERIFIED | Passed its test on a ZERO 3E. Cite the result file |
| CI-TESTED | Passed on a CI machine with the same processor type. Says nothing about RK3566 hardware, or about real PCs |
| VM-TESTED | The PC image passed `tests/image/vm.py` in a virtual machine |
| PC-TESTED | Passed in the x86-64 test copy (`tests/container/twin.sh`): same units, sandbox and tests, other processor |
| UNVERIFIED | Built, not tested where it matters |
| BLOCKED | Cannot work yet. Give the reason and the nearest alternative |

## Layout

| Path | Contents |
|---|---|
| `board/packages.txt` | Debian packages of every image |
| `board/layers/`, `board/config/` | Files that several boards share, and the text files on the NUVORA drive |
| `board/<id>/` | What differs: `board.env` (processor, start method, partitions), more packages, vendor files, boot configuration |
| `build/` | Image build, run as root on Debian or Ubuntu with the processor type of the board. `BOARD=` chooses it |
| `rootfs/` | Files copied into the image |
| `core/` | Rust workspace: `nuvorad`, `nuvora-helper`, `nuvora-diag`, `nuvora-voice`, `nuvora-console` (text screen), `nuvora-panel` (OLED) |
| `dashboard/` | Vue dashboard |
| `applications/` | One manifest per app |
| `tests/` | Host, image, container and hardware tests |
| `benchmarks/` | Benchmark suite and results |

## Commands

```sh
cargo test --manifest-path core/Cargo.toml          # core unit tests, any host
npm --prefix dashboard ci && npm --prefix dashboard run build
# Compare with HomeDroid: git clone https://github.com/sudiptacmd/homedroid /tmp/homedroid && git -C /tmp/homedroid checkout 9a5e609f
python3 scripts/render-feature-audit.py --check /tmp/homedroid
sudo build/build.sh                                 # full image of the ZERO 3E, ARM64 only
sudo BOARD=pc-x86-64 build/build.sh                 # full image for PCs, x86-64 only
sudo tests/image/vm.py IMAGE UPDATE [--console]     # PC: install, update, forced failure, rollback in a virtual machine
sudo tests/image/verify.sh                          # offline image checks, also with BOARD=
sudo tests/image/slots.sh out/bin/nuvora-helper     # update, rollback and rescue on a loop disk
sudo tests/image/grow.sh                            # growing the data partition on loop disks
sudo tests/image/drives.sh out/bin/nuvora-helper    # partitions, moving data, disk memory on a virtual drive
sudo tests/image/remote.sh out/bin/nuvora-helper    # remote drives against real SMB, NFS and SFTP servers
python3 tests/console/run.py out/bin/nuvora-console # the text screen on a pseudo terminal
PICTURES=1 cargo test -p nuvora-panel               # new reference pictures of the OLED; look at them
sudo tests/container/boot.sh up                     # start the image in a container, then tests/container/api.py
NODE_PATH=… node scripts/trailer/make.mjs REC OUT   # draw the trailer again; its first lines say how
scripts/clean-images.sh                             # after a good build: keep only the newest checked image
node scripts/i18n-check.mjs                         # every text in every language
node tests/dashboard/flows.mjs                      # use the dashboard in a real browser
python3 scripts/check-boards.py                     # every board description, without building
tests/hardware/run.sh admin@nuvora.local            # on-board checks
```

## Conventions

- Shell scripts: `set -euo pipefail`, and they must pass `shellcheck`.
- Root operations go through `nuvora-helper` as a typed request, never as a command string.
- Write large files through `append_stream` or `common::to_disk`. A file on its way to a slow card counts as memory of the service, and the kernel ends a service at its limit.
- Work goes to `main`. No other branch stays on GitHub, and one run at a time tests it. That run publishes a new version by itself, see [BUILDING](docs/BUILDING.md).
- Every release gets an entry in `CHANGELOG.md`, next to `docs/RELEASE_NOTES.md`.
- Missing sensors return `null` in the API and "not available" in the dashboard.
- Whatever comes from another computer can hang. Give it a time limit and a thread of its own, and never let a request wait for it.
- The dashboard follows the owner's design language: dark by default, one signal colour, self-hosted fonts.
- Dashboard texts are written in English and need a translation in every file of `dashboard/src/lang`. Mark names, paths and logs with `translate="no"`.
