#!/bin/bash
# Remote drives against real SMB, NFS and SFTP servers on this machine, in their own network and folders.
# Checks connecting, rights, wrong passwords, servers that vanish or change their identity, and removing. Needs root,
# samba, nfs-kernel-server, sshfs and openssh-server.
#   remote.sh HELPER_BINARY [use|nfs|vanish]     without a part: all three at the same time
set -euo pipefail
HELPER=$(realpath "${1:?helper binary}")
if [ -z "${INNER:-}" ]; then
  modprobe cifs 2>/dev/null || true; modprobe fuse 2>/dev/null || true
  one() { INNER=1 unshare -m -n -p -f --mount-proc --propagation private bash "$0" "$HELPER" "$1"; }
  [ -z "${2:-}" ] || { one "$2"; exit; }
  L=$(mktemp -d); r=0; P=()
  for p in use nfs vanish; do one $p > "$L/$p" 2>&1 & P+=($!); done
  for p in "${P[@]}"; do wait "$p" || r=1; done
  cat "$L"/*; rm -rf "$L"; exit $r
fi
PART=$2
T=$(mktemp -d); chmod 755 "$T"; bad=0
cleanup() { [ $bad = 0 ] || tail -20 "$T/log"; for m in $(awk -v t="$T" '$5 ~ "^/media/" || index($5, t) == 1 {print $5}' /proc/self/mountinfo); do umount -l "$m" 2>/dev/null || true; done; rm -rf --one-file-system "$T"; }
trap cleanup EXIT
ok() { local n=$1; shift; if "$@" >/dev/null 2>&1; then echo "PASS  $n (${SECONDS}s)"; else echo "FAIL  $n  $(cat "$T/last" 2>/dev/null)"; bad=1; fi; }
ip link set lo up
mount -t tmpfs tmpfs /media 2>/dev/null || { mkdir -p /media; mount -t tmpfs tmpfs /media; }
mount -t tmpfs tmpfs /run; mkdir -p /run/sshd /run/lock /run/samba
# Accounts for this test only, in this private view of /etc.
cp -a /etc "$T/etc"; mount --bind "$T/etc" /etc
getent group media >/dev/null || groupadd -g 2010 media; id nuvora-remote >/dev/null 2>&1 || useradd -u 2031 -M -s /usr/sbin/nologin nuvora-remote
useradd -m -d "$T/visitor" -s /bin/bash visitor; echo "visitor:right, pass=word" | chpasswd
echo user_allow_other > /etc/fuse.conf
mkdir -p "$T/srv/deep er" "$T/library" "$T/share" "$T/bin"; echo hello > "$T/srv/greeting"; chown -R visitor "$T/srv"; mkdir "$T/srv/empty"; chown visitor "$T/srv/empty"
# SMB on its own port, reachable by name and password only
cat > "$T/smb.conf" <<C
[global]
smb ports = 4450
interfaces = lo
bind interfaces only = yes
private dir = $T/smb
state directory = $T/smb
cache directory = $T/smb
lock directory = $T/smb
pid directory = $T/smb
ncalrpc dir = $T/smb/rpc
passdb backend = tdbsam:$T/smb/p.tdb
map to guest = never
[Films]
path = $T/srv
read only = no
C
mkdir -p "$T/smb/rpc"; printf 'right, pass=word\nright, pass=word\n' | smbpasswd -c "$T/smb.conf" -s -a visitor >/dev/null
smb() { setsid smbd -s "$T/smb.conf" -F --no-process-group > "$T/smbd.log" 2>&1 & for _ in $(seq 50); do ss -Hltn "sport = :4450" | grep -q . && return; sleep 0.1; done; tail -5 "$T/smbd.log"; }
smb
# SFTP
ssh-keygen -q -t ed25519 -N '' -f "$T/host1"; ssh-keygen -q -t ed25519 -N '' -f "$T/host2"
sftp_up() { "$(command -v sshd)" -f /dev/null -p 2222 -h "$T/$1" -o PidFile="$T/sshd.pid" -o UsePAM=no -o PasswordAuthentication=yes -o StrictModes=no -o AuthorizedKeysFile="$T/keys" -o "Subsystem=sftp internal-sftp"; }
touch "$T/keys"; sftp_up host1
# The helper itself. This is not a NuvoraOS machine, so nothing here may start or stop its services.
printf '#!/bin/sh\nexit 0\n' > "$T/bin/systemctl"; printf '#!/bin/bash\nwhile [ "$1" != -- ]; do shift; done; shift; exec "$@"\n' > "$T/bin/systemd-run"; chmod +x "$T"/bin/*
PATH=$T/bin:$PATH NUVORA_STATE=$T/state NUVORA_SHARE=$T/share NUVORA_RUN=/run/nuvora NUVORA_APPS=$T/apps NUVORA_MEDIA=$T/library "$HELPER" >> "$T/log" 2>&1 & H=$!
ask() { timeout 100 python3 - /run/nuvora/helper.sock "$1" > "$T/last" <<'Y'
import socket, sys, json
s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); s.sendall(sys.argv[2].encode() + b"\n")
for l in s.makefile():
    m = json.loads(l)
    if "progress" not in m: print(l.strip()); sys.exit("err" in m)
sys.exit(2)
Y
}
for _ in $(seq 100); do [ -S /run/nuvora/helper.sock ] && break; sleep 0.1; done
ask '{"op":"probe"}' || true
# set NAME KIND FOLDER MORE [PASSWORD]
set_() { ask "$(python3 -c 'import json,sys
a=sys.argv; r={"dir":a[1],"kind":a[2],"host":"127.0.0.1","folder":a[3],**json.loads(a[4])}
print(json.dumps({"op":"remote_set","remote":r,"password":a[5] if len(a)>5 else None}))' "$@")"; }
refused() { local why=$1; shift; ! "$@" && grep -q "$why" "$T/last"; }
drop() { ask "{\"op\":\"remote_remove\",\"dir\":\"$1\"}"; }
state() { python3 -c 'import json,sys; s=json.load(open("/run/nuvora/remotes.json"))[sys.argv[1]]; sys.exit(s["on"]!=(sys.argv[2]=="on"))' "$1" "$2"; }
soon() { for _ in $(seq "$1"); do "${@:2}" 2>/dev/null && return 0; sleep 1; done; return 1; }
PW='right, pass=word'; SMB='{"user":"visitor","port":4450,"encrypt":true}'
ident() { ask '{"op":"remote_identity","host":"127.0.0.1","port":2222}'; }
answer() { python3 -c 'import json,sys; v=json.load(open(sys.argv[1])); print(v.get("ok",v)[sys.argv[2]])' "$T/last" "$1"; }

if [ "$PART" = use ]; then
ok "SMB: a wrong password is refused, in words" refused "Check the user name" set_ nas smb Films "$SMB" wrong
ok "a drive that never worked is not kept" sh -c "[ ! -e /media/nas ] && ! grep -q nas '$T/state/system/remotes.json'"
ok "SMB: a missing share is named" refused "no such folder" set_ nas smb Nothing "$SMB" "$PW"
ok "SMB: encrypted, with a password full of signs" set_ nas smb Films "$SMB" "$PW"
ok "SMB: the connection is encrypted and nothing there can run here" sh -c "grep ' /media/nas ' /proc/mounts | grep seal | grep nosuid | grep nodev | grep -q noexec"
ok "SMB: read and write as the media group" setpriv --reuid=2031 --regid=2010 --clear-groups sh -c 'grep -q hello /media/nas/greeting && echo x > /media/nas/new'
ok "the password is stored encrypted and is on no command line or saved list" sh -c "! grep -rqF 'right, pass' '$T/state' && ! ls /run/nuvora/.smb-nas"
ok "a new server needs the password again" refused "type the password again" set_ nas smb Films '{"user":"other","port":4450,"encrypt":true}'
ok "a change that fails brings the old drive back" sh -c "grep -q hello /media/nas/greeting"
ok "it appears in the media library" set_ nas smb Films '{"user":"visitor","port":4450,"encrypt":true,"library":true}'
ok "with its files" grep -q hello "$T/library/nas/greeting"
ok "the library cannot move while it shows files of others" refused "remote drive" ask '{"op":"relocate","what":"media","device":"sda1"}'
ok "a folder in the library is never covered" sh -c "mkdir '$T/library/other'; echo mine > '$T/library/other/f'"
ok "and the reason is given" refused "already has a folder" set_ other smb Films '{"user":"visitor","port":4450,"library":true}' "$PW"
set_ ro smb "Films/deep er" '{"user":"visitor","port":4450,"read_only":true}' "$PW" || true
ok "read only: no writing" sh -c "mountpoint -q /media/ro && ! touch /media/ro/x"
drop ro || true
ok "SFTP: the identity is shown first" ident
KEY=$(answer host_key); answer own_key > "$T/own"
ok "SFTP: and matches the server" [ "$(cut -d' ' -f1,2 "$T/host1.pub")" = "$KEY" ]
S1="{\"user\":\"visitor\",\"port\":2222,\"host_key\":\"$KEY\"}"
ok "SFTP: not without a confirmed identity" refused "identity" set_ box sftp "$T/srv" '{"user":"visitor","port":2222}' "$PW"
ok "SFTP: a wrong password is refused" refused "Check the user name\|did not work\|reset" set_ box sftp "$T/srv" "$S1" wrong
ok "SFTP: with a password" set_ box sftp "$T/srv" "$S1" "$PW"
ok "SFTP: read and write" setpriv --reuid=2000 --regid=2010 --clear-groups sh -c 'grep -q hello /media/box/greeting && echo y > /media/box/new2'
ok "SFTP: its program has no rights" sh -c "ps -eo user:20,args | grep '[s]shfs' | grep -q '^nuvora-remote'"
drop box || true
cat "$T/own" > "$T/keys"
ok "SFTP: with this server's own key" set_ box sftp "$T/srv" "$S1" ""
ok "SFTP: files" grep -q hello /media/box/greeting
drop box; drop nas
ok "removing leaves no trace here" sh -c "[ ! -e /media/nas ] && [ ! -e '$T/library/nas' ] && [ ! -e '$T/state/remote/nas' ] && [ ! -e /media/box ]"
ok "and deletes nothing there" sh -c "grep -q hello '$T/srv/greeting' && [ -e '$T/srv/new' ] && [ -e '$T/srv/new2' ]"
ok "a server that is not there is no riddle" refused "cannot be reached\|does not answer" set_ gone smb x '{"port":4999}'
fi

if [ "$PART" = nfs ]; then
if grep -qw nfsd /proc/filesystems || modprobe nfsd 2>/dev/null; then
  mkdir -p /run/rpcbind /var/lib/nfs; mount -t tmpfs tmpfs /var/lib/nfs; mkdir -p /var/lib/nfs/{sm,sm.bak,v4recovery,rpc_pipefs}; touch /var/lib/nfs/{etab,rmtab,state}
  mount --bind "$T/srv" "$T/srv"; mkdir -p /srv/nfs 2>/dev/null || true
  echo "$T/srv 127.0.0.1(rw,no_subtree_check,insecure,fsid=1,sync)" > /etc/exports
  mount -t nfsd nfsd /proc/fs/nfsd 2>/dev/null || true
  if rpcbind -w 2>/dev/null || rpcbind; rpc.nfsd --grace-time 10 --lease-time 10 -V 4 -N 3 2 2>"$T/last"; exportfs -ra 2>>"$T/last"; rpc.mountd -N 3 2>>"$T/last"; then
    ok "NFS: connect" set_ box3 nfs "$T/srv" '{}'
    ok "NFS: files" timeout 30 grep -q hello /media/box3/greeting
    ok "NFS: a folder that is not exported" refused "no such folder\|refuses" set_ box4 nfs /nothing '{}'
    drop box3 || true; rpc.nfsd 0 || true
  else echo "SKIP  NFS: the server does not start here"; fi
else echo "SKIP  NFS: no server in this kernel"; fi
fi

if [ "$PART" = vanish ]; then
ident; KEY=$(answer host_key); S1="{\"user\":\"visitor\",\"port\":2222,\"host_key\":\"$KEY\"}"
ok "SMB: connected, in the library" set_ nas smb Films '{"user":"visitor","port":4450,"encrypt":true,"library":true}' "$PW"
ok "SFTP: connected" set_ box sftp "$T/srv" "$S1" "$PW"
# The other computers vanish while programs use their folders.
soon 10 state nas on || true
kill "$(cat "$T/sshd.pid")"; pkill -x sshd || true; pkill -x sshd-session || true; pkill -x smbd || true
B=$(date +%s); ask '{"op":"probe"}' >/dev/null; ok "this server goes on at once when others vanish" [ $(($(date +%s) - B)) -lt 3 ]
soon 80 state nas off & P1=$!; soon 80 state box off & P2=$!
ok "SMB: noticed" wait $P1; ok "SFTP: noticed" wait $P2
ok "requests are still answered" ask '{"op":"probe"}'
smb; sftp_up host2
ok "SMB: comes back by itself" soon 100 grep -qs hello /media/nas/greeting
ok "SMB: also in the library" soon 5 grep -qs hello "$T/library/nas/greeting"
ok "SFTP: another identity is not trusted" soon 90 grep -q "another identity" /run/nuvora/remotes.json
ok "and nothing is mounted" sh -c "! mountpoint -q /media/box"
ok "remove the SMB drive" drop nas; ok "remove a drive whose server is away" drop box
fi
kill $H; exit $bad
