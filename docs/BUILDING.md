# Building

The image is built on native ARM64 only: an ARM64 Debian or Ubuntu machine, a cloud ARM runner, or the ZERO 3E itself. There is no emulation, so an ordinary PC can build and test the core and dashboard but not the image.

## The usual way: GitHub Actions

Every push to `main` runs `.github/workflows/image.yml` on an ARM64 runner. It tests the core, builds the image, checks it offline, tests updates and rollback, starts the system in a container and tests the API. A tag such as `v1.2.3` also publishes the image as a release.

To also install and test every app and build the image twice, start the workflow by hand with **apps** and **twice** switched on. That takes much longer. Runner minutes on a private repository count against the account's allowance.

## On your own ARM64 machine

Needs about 25 GB of free space, Docker or a Debian 12 environment for the core, Node 22, and these packages:

```sh
sudo apt install mmdebstrap curl cpp device-tree-compiler e2fsprogs dosfstools mtools fdisk xz-utils zstd jq openssl python3 cpio
```

```sh
npm --prefix dashboard ci && npm --prefix dashboard run build
# Build the core on Debian 12, so that it matches the libraries in the image
cargo build --release --locked --manifest-path core/Cargo.toml
mkdir -p out/bin && cp core/target/release/{nuvorad,nuvora-helper,nuvora-diag} out/bin/
sudo COMMIT=$(git rev-parse --short=12 HEAD) build/build.sh
sudo tests/image/verify.sh
```

`build/build.sh` never writes to a drive. It only creates files in `out/`:

| File | Use |
|---|---|
| `nuvoraos-VERSION-radxa-zero-3e.img.xz` | Write to a card |
| `nuvoraos-VERSION-radxa-zero-3e.update` | For servers that already run NuvoraOS |
| `SHA256SUMS`, `packages.txt` | Checksums and the exact package list |

## Why two builds match

- Debian packages come from `snapshot.debian.org` at the date in `board/radxa-zero-3e/board.env`.
- Radxa and Rockchip files are pinned by SHA-256 in `vendor.lock`. Radxa deletes older packages, so copies are kept in the release `build-files`. After adding a package from Radxa's server to `vendor.lock`, start the workflow **vendor**, then change its address to that release. Apps and languages are pinned by digest in `applications/`.
- File times, partition ids and file system ids are fixed.

Run the workflow with **twice** to prove it: it builds two images from nothing and compares them.

## Making a release

1. Raise the number in `VERSION` (and in `core/Cargo.toml` and `dashboard/package.json`), and write what changed in `docs/RELEASE_NOTES.md`.
2. Run the workflow with **apps** switched on, and wait until it passes.
3. Push a tag with the same number: `git tag v1.2.3 && git push origin v1.2.3`. The workflow builds the image, tests it and publishes the release.

Every server looks at the newest release once a day and offers it on its Updates page. The repository it asks is in `rootfs/usr/share/nuvora/update-repo`; change it in a fork. While the repository is private, each server needs an access token that can read it.

This fits in a free GitHub account. Release files have no limit in total (2 GB for each file). A private repository gets a limited amount of runner time each month and 500 MB for files attached to runs, so runs keep the image only when **keep** is switched on. A public repository has free runner time.

## Common changes

| Change | Where |
|---|---|
| Version number | `VERSION` |
| Debian packages | `board/radxa-zero-3e/packages.txt` |
| Newer Debian packages | `SNAPSHOT` and `SOURCE_DATE_EPOCH` in `board.env` |
| Kernel, bootloader, Rockchip libraries | `vendor.lock`, and `KERNEL` in `board.env`. Benchmark a new kernel before keeping it |
| Add or update an app | `applications/<id>/app.toml`, then `python3 scripts/pin-apps.py --refresh <id>` |

## Testing on an ordinary PC

`tests/container/twin.sh` makes an x86-64 copy of the system from the same Debian packages, units and sandbox settings. It is quick for work on the core, dashboard and app recipes. It is never shipped and does not replace the ARM64 tests.
