# Building

Each image is built on a machine with its own processor type, without emulation: the one for the ZERO 3E on ARM64, the one for PCs on x86-64. Debian or Ubuntu, WSL and cloud runners all work.

## The usual way: GitHub Actions

Every push to `main` runs `.github/workflows/image.yml`, once for each board. It tests the core, builds the image, checks it offline, tests updates and rollback, starts the system in a container and tests the API. The PC image is also installed and updated in a virtual machine. A push with a new number in `VERSION` also tests every app and publishes the images as one release.

To test every app or build the image twice without a release, start the workflow by hand with **apps** or **twice** switched on. That takes much longer. Runner minutes on a private repository count against the account's allowance.

```mermaid
flowchart TB
  subgraph "Once for each board, on its own processor type"
    A["Rust core and dashboard"] --> B["Image<br/>build/build.sh"]
    Q["Pinned packages"] --> B
    B --> C["Check of the files<br/>verify.sh"]
    C --> D["Updates and going back<br/>slots.sh, PC: virtual machine"]
    D --> E["Started in a container<br/>api.py, with apps: every app"]
  end
  E -->|"only with a new number in VERSION, when everything passed"| R["Release on GitHub"]
  R --> S["Servers offer the update"]
```

## On your own machine

Needs about 25 GB of free space, Docker or a Debian 12 environment for the core, Node 22, and these packages:

```sh
sudo apt install mmdebstrap curl cpp device-tree-compiler e2fsprogs dosfstools mtools fdisk xz-utils zstd jq openssl python3 cpio
```

```sh
npm --prefix dashboard ci && npm --prefix dashboard run build
# Build the core on Debian 12, so that it matches the libraries in the image
cargo build --release --locked --manifest-path core/Cargo.toml
mkdir -p out/bin && cp core/target/release/{nuvorad,nuvora-helper,nuvora-diag,nuvora-voice,nuvora-panel,nuvora-console} out/bin/
export BOARD=radxa-zero-3e   # or pc-x86-64
sudo -E COMMIT=$(git rev-parse --short=12 HEAD) build/build.sh
sudo -E tests/image/verify.sh
```

`build/build.sh` never writes to a drive. It only creates files in `out/`:

| File | Use |
|---|---|
| `nuvoraos-VERSION-BOARD.img.xz` | Write to a card or USB stick |
| `nuvoraos-VERSION-BOARD.update` | For servers that already run NuvoraOS |
| `SHA256SUMS`, `packages.txt` | Checksums and the exact package list |

## The PC image in a virtual machine

```sh
sudo apt install qemu-system-x86 ovmf mtools zstd python3-pyte
sudo tests/image/vm.py out/nuvoraos-*-pc-x86-64.img out/nuvoraos-*-pc-x86-64.update
```

This starts the image as a USB stick with Secure Boot on, sets it up, installs it on an empty virtual drive, starts from there, and updates it. It then installs one update with a damaged kernel and one that never gets ready, and expects the system to come back by itself. `--console` does the setup and installation with the keyboard. It needs `/dev/kvm` and about 12 GB of free space.

## Why two builds match

- Debian packages come from `snapshot.debian.org` at the date in the `board.env` of the board.
- Radxa and Rockchip files are pinned by SHA-256 in `vendor.lock`. Radxa deletes older packages, so copies are kept in the release `build-files`. After adding a package from Radxa's server to `vendor.lock`, start the workflow **vendor**, then change its address to that release. Apps and languages are pinned by digest in `applications/`.
- File times, partition ids and file system ids are fixed.

Run the workflow with **twice** to prove it: it builds two images from nothing and compares them.

## Making a release

1. Raise the number in `VERSION` (and in `core/Cargo.toml` and `dashboard/package.json`), and write what changed in `docs/RELEASE_NOTES.md` and `CHANGELOG.md`.
2. Push to `main`. A number that is not published yet makes this run a release: it also tests every app on every image, and publishes the release with its tag only if everything passed. If something fails, fix it and push again.

Every server looks at the newest release once a day and offers it on its Updates page. The repository it asks is in `rootfs/usr/share/nuvora/update-repo`; change it in a fork. While the repository is private, each server needs an access token that can read it.

This fits in a free GitHub account. Release files have no limit in total (2 GB for each file). A private repository gets a limited amount of runner time each month and 500 MB for files attached to runs, so runs keep the image only when **keep** is switched on. A public repository has free runner time.

## Common changes

| Change | Where |
|---|---|
| Version number | `VERSION` |
| Debian packages | `board/packages.txt` for all, `board/<id>/packages.txt` for one |
| NVIDIA driver | `NVIDIA`, `NVIDIA_SOURCE` and `NVIDIA_PARTS` in `board/pc-x86-64/board.env` |
| Newer Debian packages | `SNAPSHOT` and `SOURCE_DATE_EPOCH` in `board.env` |
| Kernel, bootloader, Rockchip libraries | `vendor.lock`, and `KERNEL` in `board.env`. Benchmark a new kernel before keeping it |
| Add or update an app | `applications/<id>/app.toml`, then `python3 scripts/pin-apps.py --refresh <id>` and `--lock amd64` for the files that PCs get |

## Testing on an ordinary PC

`tests/container/twin.sh` makes an x86-64 copy of the board's system from the same Debian packages, units and sandbox settings. It is quick for work on the core, dashboard and app recipes. It is never shipped and does not replace the ARM64 tests.
