set -eu
unit=$1
root=/var/lib/termloop-jobs/$unit
sudo -n install -d -m 755 "$root" "$root/source"
sudo -n install -d -m 700 -o "$(id -u)" -g "$(id -g)" "$root/home" "$root/workspace"
sudo -n systemd-run --quiet --collect --unit="termloop-docker-$unit" --property=TimeoutStopSec=5 -- /usr/bin/python3 -I -c "$2" "$root/docker.sock" "$(id -u)" "$(id -g)"
for i in $(seq 1 100); do
    if test -S "$root/docker.sock"; then exit 0; fi
    sleep .1
done
exit 1
