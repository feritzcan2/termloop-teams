set -eu
sudo -n systemctl stop "tl-$1.service" 2>/dev/null || true
sudo -n systemctl stop "termloop-docker-$1.service" 2>/dev/null || true
if sudo -n systemctl is-active --quiet "tl-$1.service" "termloop-docker-$1.service"; then exit 1; fi
sudo -n flock -n -E 42 /run/termloop-docker.lock sh -ec '
    if mountpoint -q /workspace && test /workspace -ef "/var/lib/termloop-jobs/$1/workspace"; then umount /workspace; fi
' sh "$1" || test $? = 42
sudo -n rm -rf -- "/var/lib/termloop-jobs/$1" "/tmp/termloop-$1.tar" "/run/termloop-registry-$1"
