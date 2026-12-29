#!/usr/bin/env python3
"""Turn Moby's list of system calls for containers into the form that crun reads.

    python3 scripts/seccomp.py default.json > rootfs/usr/share/nuvora/seccomp.json

Source: github.com/moby/profiles, seccomp/default.json (Apache-2.0). THIRD_PARTY.md has the version.
Containers here get no administrator capability, so everything that Moby ties to one is left out."""
import json, sys

CAPS = {"CAP_CHOWN", "CAP_DAC_OVERRIDE", "CAP_FOWNER", "CAP_FSETID", "CAP_KILL", "CAP_SETGID", "CAP_SETUID", "CAP_SETFCAP", "CAP_NET_BIND_SERVICE", "CAP_SYS_CHROOT"}
src = json.load(open(sys.argv[1], encoding="utf-8"))
out = []
for s in src["syscalls"]:
    need, no = s.get("includes") or {}, s.get("excludes") or {}
    arches = need.get("arches")
    if arches and not {"amd64", "arm64"} & set(arches):
        continue
    if set(need.get("caps") or []) - CAPS or set(no.get("caps") or []) & CAPS:
        continue
    rule = {"names": s["names"], "action": s["action"]}
    if s.get("errnoRet") is not None:
        rule["errnoRet"] = s["errnoRet"]
    if s.get("args"):
        rule["args"] = s["args"]
    out.append(rule)
print(json.dumps({"defaultAction": src["defaultAction"], "defaultErrnoRet": src.get("defaultErrnoRet", 1), "architectures": ["SCMP_ARCH_AARCH64", "SCMP_ARCH_ARM", "SCMP_ARCH_X86_64", "SCMP_ARCH_X86"], "syscalls": out}, separators=(",", ":")))
