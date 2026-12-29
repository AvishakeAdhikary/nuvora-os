#!/usr/bin/env python3
"""Pin every app file: image index digests and archive SHA-256 sums.

  pin-apps.py                 fill in empty pins in applications/
  pin-apps.py --refresh ID    look the pins of these apps up again
  pin-apps.py --check         fail if any pin is empty (no network)
  pin-apps.py --amd64 DIR     write a copy of the catalogue for an x86-64 test machine

Pins come from the publisher: the registry for images, and the GitHub API or the publisher's own
checksum file for archives. Anything else is downloaded and hashed.
"""
import hashlib, json, os, pathlib, re, shutil, sys, urllib.error, urllib.parse, urllib.request
from concurrent.futures import ThreadPoolExecutor

ROOT = pathlib.Path(__file__).resolve().parent.parent / "applications"
UA = {"User-Agent": "pin-apps/1"}
ACCEPT = ", ".join(["application/vnd.oci.image.index.v1+json", "application/vnd.docker.distribution.manifest.list.v2+json",
                    "application/vnd.oci.image.manifest.v1+json", "application/vnd.docker.distribution.manifest.v2+json"])


def get(url, headers={}, method="GET"):
    return urllib.request.urlopen(urllib.request.Request(url, headers={**UA, **headers}, method=method), timeout=60)


def image(ref):
    host, rest = ref.split("/", 1)
    name, _, tag = rest.partition(":")
    api = "registry-1.docker.io" if host == "docker.io" else host
    url = f"https://{api}/v2/{name}/manifests/{tag or 'latest'}"
    head = {"Accept": ACCEPT}
    try:
        r = get(url, head)
    except urllib.error.HTTPError as e:
        if e.code != 401:
            raise
        ch = dict(re.findall(r'(\w+)="([^"]*)"', e.headers["WWW-Authenticate"]))
        q = urllib.parse.urlencode({"service": ch.get("service", ""), "scope": f"repository:{name}:pull"})
        tok = json.load(get(f"{ch['realm']}?{q}"))
        r = get(url, {**head, "Authorization": "Bearer " + (tok.get("token") or tok["access_token"])})
    body = r.read()
    arches = {m["platform"]["architecture"] for m in json.loads(body).get("manifests", []) if "platform" in m}
    if arches and "arm64" not in arches:
        raise SystemExit(f"{ref}: no arm64 image, only {sorted(arches)}")
    return "sha256:" + hashlib.sha256(body).hexdigest()


def archive(url):
    m = re.match(r"https://github\.com/([^/]+/[^/]+)/releases/download/([^/]+)/(.+)", url)
    if m:
        h = {"Authorization": "Bearer " + os.environ["GH_TOKEN"]} if os.environ.get("GH_TOKEN") else {}
        rel = json.load(get(f"https://api.github.com/repos/{m[1]}/releases/tags/{m[2]}", h))
        for a in rel["assets"]:
            if a["name"] == urllib.parse.unquote(m[3]):
                if (a.get("digest") or "").startswith("sha256:"):
                    return a["digest"][7:]
                break
        else:
            raise SystemExit(f"{url}: not in the release. It has: " + ", ".join(a["name"] for a in rel["assets"]))
    if url.startswith("https://pkgs.tailscale.com/"):
        return get(url + ".sha256").read().decode().split()[0]
    s = hashlib.sha256()
    with get(url) as r:
        while b := r.read(1 << 20):
            s.update(b)
    return s.hexdigest()


def to_amd64(url):
    if "filez.com" in url or "rknn-toolkit2" in url:  # no x86-64 form; never loaded there
        return url
    if "huggingface.co/" in url or "/nuvora-os/releases/download/build-files/" in url:  # models
        return url
    if "k2-fsa/sherpa-onnx" in url:  # models are the same files everywhere
        return url.replace("-rknn-linux-aarch64-shared", "-linux-x64-shared-lib")
    if "/archive/" in url or "papermc" in url:
        return url
    if "jellyfin-ffmpeg" in url:
        return url.replace("linuxarm64", "linux64")
    if "docker.com/linux/static" in url:
        return url.replace("aarch64", "x86_64")
    if "/filex/" in url:
        return url.replace("arm64", "x86_64")
    for a, b in [("linux-core-arm64", "linux-core-x64"), ("opencode-linux-arm64", "opencode-linux-x64"),
                 (".linux-arm64", ".linux-x64"), ("aarch64", "x86_64"), ("arm64", "amd64")]:
        if a in url:
            return url.replace(a, b)
    raise SystemExit(f"{url}: no x86-64 name known")


def pin(path, again, amd64=False):
    text = path.read_text(encoding="utf-8")

    def im(m):
        return m[1] + image(m[2]) + '"' if (again or not m[3]) and ":" in m[2] else m[0]

    def ar(m):
        url = to_amd64(m[1]) if amd64 else m[1]
        return f'url = "{url}"\nsha256 = "{archive(url)}"' if again or not m[2] or url != m[1] else m[0]

    if not amd64:
        text = re.sub(r'(reference = "([^"]+)"\ndigest = ")([^"]*)"', im, text)
    text = re.sub(r'url = "([^"]+)"\nsha256 = "([^"]*)"', ar, text)
    path.write_text(text, encoding="utf-8", newline="\n")
    return path.parent.name


def main():
    a = sys.argv[1:]
    files = sorted(ROOT.glob("*/app.toml")) + [ROOT / "runtimes.toml"]
    if a[:1] == ["--check"]:
        bad = [str(f) for f in files if re.search(r'^(digest|sha256) = ""', f.read_text(encoding="utf-8"), re.M)]
        sys.exit("empty pins: " + ", ".join(bad) if bad else 0)
    amd = a[:1] == ["--amd64"]
    if amd:
        out = pathlib.Path(a[1])
        shutil.copytree(ROOT, out, dirs_exist_ok=True)
        files = sorted(out.glob("*/app.toml"))
    again = a[1:] if a[:1] == ["--refresh"] else []
    if again:
        files = [f for f in files if f.parent.name in again]
    errors = 0
    with ThreadPoolExecutor(6) as ex:
        for f, r in [(f, ex.submit(pin, f, bool(again), amd)) for f in files]:
            try:
                r.result()
            except (Exception, SystemExit) as e:
                errors += 1
                print(f"{f.parent.name}: {e}", file=sys.stderr)
    sys.exit(errors != 0)


main()
