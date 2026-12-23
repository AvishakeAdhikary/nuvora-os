# Building

The image is built on native ARM64 only: an ARM64 Debian or Ubuntu machine, a cloud ARM runner, or the ZERO 3E itself. There is no emulation, so an ordinary PC can build and test the core and dashboard but not the image.

## The usual way: GitHub Actions

Every push to `main` runs `.github/workflows/image.yml` on an ARM64 runner. It tests the core, builds the image, checks it offline, tests updates and rollback, starts the system in a container and tests the API. The image is attached to the run as `nuvoraos`.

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
sudo SIGNING_KEY=/path/to/update-key.pem COMMIT=$(git rev-parse --short=12 HEAD) build/build.sh
sudo tests/image/verify.sh
```

`build/build.sh` never writes to a drive. It only creates files in `out/`:

| File | Use |
|---|---|
| `nuvoraos-VERSION-radxa-zero-3e.img.xz` | Write to a card |
| `nuvoraos-VERSION-radxa-zero-3e.update` | Upload on the Updates page |
| `SHA256SUMS`, `packages.txt` | Checksums and the exact package list |

## Why two builds match

- Debian packages come from `snapshot.debian.org` at the date in `board/radxa-zero-3e/board.env`.
- Radxa and Rockchip files are pinned by SHA-256 in `vendor.lock`. Apps and languages are pinned by digest in `applications/`.
- File times, partition ids and file system ids are fixed.

Run the workflow with **twice** to prove it: it builds two images from nothing and compares them.

## Signing key

Updates are signed with an Ed25519 key. The public half is in `rootfs/usr/share/nuvora/update-key.pub`. The private half must stay out of the repository; CI reads it from the secret `UPDATE_SIGNING_KEY`. **If it is lost, existing servers can never be updated through the dashboard again.** Without a key, the build still works, but servers refuse the update file.

To make your own:

```sh
openssl genpkey -algorithm ed25519 -out update-key.pem
openssl pkey -in update-key.pem -pubout -outform DER | tail -c 32 | xxd -p -c 32 | tr -d '\n' > rootfs/usr/share/nuvora/update-key.pub
```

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
