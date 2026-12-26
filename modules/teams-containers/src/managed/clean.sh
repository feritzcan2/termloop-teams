# Only the server-owned, dedicated VM reaches this script.
set -eu
sudo -n systemctl stop 'tl-*.service' || true
if command -v docker >/dev/null; then
    ids=$(sudo -n docker ps -aq)
    if [ -n "$ids" ]; then sudo -n docker rm -fv $ids >/dev/null; fi
fi
if mountpoint -q /workspace; then sudo -n umount /workspace; fi
sudo -n rm -rf -- /run/termloop-registry /workspace /source /tmp/termloop.tar /var/lib/termloop-job
