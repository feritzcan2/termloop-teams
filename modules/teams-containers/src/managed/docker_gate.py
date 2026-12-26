"""One private socket per job. The first Docker request takes the VM-wide
lock until this service ends. A waiting job never cleans up another job."""
import asyncio
import fcntl
import os
import subprocess
import sys

socket_path, uid, gid = sys.argv[1:]
ready = asyncio.Lock()
owner = None


async def reserve():
    global owner
    async with ready:
        if owner is not None:
            return
        guard = open("/run/termloop-docker.lock", "a")
        await asyncio.to_thread(fcntl.flock, guard, fcntl.LOCK_EX)
        # Only the lock holder can see containers left by the preceding job.
        ids = subprocess.check_output(["docker", "ps", "-aq"]).split()
        if ids:
            subprocess.run(["docker", "rm", "-fv", *ids], check=True)
        for resource in ("network", "volume"):
            subprocess.run(["docker", resource, "prune", "-af" if resource == "volume" else "-f"], check=True)
        # Compose resolves bind sources in the daemon's mount namespace.
        # Other jobs see their private systemd mounts at the same path.
        if subprocess.run(["mountpoint", "-q", "/workspace"]).returncode == 0:
            subprocess.run(["umount", "/workspace"], check=True)
        workspace = os.path.join(os.path.dirname(socket_path), "workspace")
        subprocess.run(["mount", "--bind", workspace, "/workspace"], check=True)
        owner = guard


async def pump(reader, writer):
    while chunk := await reader.read(65536):
        writer.write(chunk)
        await writer.drain()
    writer.write_eof()


async def proxy(reader, writer):
    upstream = None
    try:
        await reserve()
        source, upstream = await asyncio.open_unix_connection("/run/docker.sock")
        await asyncio.gather(pump(reader, upstream), pump(source, writer))
    finally:
        writer.close()
        if upstream:
            upstream.close()


async def main():
    server = await asyncio.start_unix_server(proxy, socket_path)
    os.chown(socket_path, int(uid), int(gid))
    os.chmod(socket_path, 0o600)
    async with server:
        await server.serve_forever()


asyncio.run(main())
