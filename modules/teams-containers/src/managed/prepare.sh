# Runs only inside the dedicated project VM. The input is the operator's
# bootstrap, never a file from the checkout.
set -eu
if ! sudo -n test -f /var/lib/termloop-ready; then
    # Keep apt and sudo from reading the script from standard input.
    bootstrap=$(mktemp)
    trap 'rm -f "$bootstrap"' EXIT
    cat > "$bootstrap"
    sudo -n apt-get update -qq
    sudo -n env DEBIAN_FRONTEND=noninteractive apt-get install -qy --no-install-recommends docker.io docker-compose-v2 git
    sudo -n usermod -aG docker "$(id -un)"
    sudo -n systemctl enable --now docker
    sudo -n env DEBIAN_FRONTEND=noninteractive sh -eu "$bootstrap"
    sudo -n docker info >/dev/null
    sudo -n touch /var/lib/termloop-ready
fi
sudo -n docker info >/dev/null
sudo -n docker compose version >/dev/null
ids=$(sudo -n docker ps -aq)
if [ -n "$ids" ]; then sudo -n docker rm -fv $ids >/dev/null; fi
sudo -n docker volume prune -af >/dev/null
sudo -n docker network prune -f >/dev/null
if mountpoint -q /workspace; then sudo -n umount /workspace; fi
sudo -n rm -rf -- /workspace /source /var/lib/termloop-jobs /var/lib/termloop-job
sudo -n mkdir -m 755 /source /workspace /var/lib/termloop-jobs
sudo -n install -d -m 700 -o "$(id -u)" -g "$(id -g)" /var/cache/termloop
