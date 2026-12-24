#!/bin/bash
# tests/run.sh for dist/aarch64/ruffle-pogue on an x86-64 computer: in an emulated ARM64 one (qemu-system-aarch64) with Linux 5.15, which
# is among the oldest that can shut a game in, and Mesa's software graphics. It has no network and no disk, and is gone when it ends. It says
# that the program is whole and right, and nothing about speed, a real graphics card or a real ARM64 processor. Takes about half an hour.
cd "$(dirname "$0")/.." || exit 1
command -v qemu-system-aarch64 > /dev/null || { echo "qemu-system-aarch64 is missing" >&2; exit 2; }
[ -x dist/aarch64/ruffle-pogue ] || { echo "there is no dist/aarch64/ruffle-pogue" >&2; exit 1; }
image=ruffle-pogue-test-aarch64 work=$PWD/build/aarch64-test
docker image inspect $image > /dev/null 2>&1 && [ ! docker/aarch64-test/Dockerfile -nt "$work/image" ] || {
    mkdir -p "$work" && docker build -q --platform linux/arm64 -t $image docker/aarch64-test && touch "$work/image"; } || exit 1
new=$(mktemp -d "$work/root.XXXXXX")
trap 'rm -rf "${new:?}"' EXIT
mkdir "$new/root"
container=$(docker create --platform linux/arm64 $image true) && docker export "$container" | tar -C "$new/root" -x --exclude='dev/*'; docker rm "$container" > /dev/null
mv "$new/root/vmlinuz" "$new/vmlinuz.gz"
mkdir -p "$new/root/pogue/dist"
cp -r tests "$new/root/pogue/"
cp dist/aarch64/ruffle-pogue "$new/root/pogue/dist/"
mkdir "$new/root/pogue/build"
[ ! -x build/aarch64/ruffle-pogue-escape ] || cp build/aarch64/ruffle-pogue-escape "$new/root/pogue/build/"
cat > "$new/root/init" <<INIT
#!/bin/bash
export PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root
mount -t proc proc /proc; mount -t sysfs sys /sys; mount -t devtmpfs dev /dev 2> /dev/null
mkdir -p /dev/shm /tmp; mount -t tmpfs shm /dev/shm
ln -s /proc/self/fd /dev/fd 2> /dev/null
chown -R 1000:1000 /pogue
uname -srm; cat /sys/kernel/security/lsm 2> /dev/null
setpriv --reuid 1000 --regid 1000 --clear-groups env HOME=/pogue SLOWER=${SLOWER:-20} ${ONLY:+ONLY="$ONLY"} bash /pogue/tests/run.sh
echo "== status \$?"
echo o > /proc/sysrq-trigger
sleep 60
INIT
chmod +x "$new/root/init"
(cd "$new/root" && find . -print0 | cpio --null -o -H newc -R 0:0 --quiet) > "$new/initrd"
rm -rf "${new:?}/root"
timeout $((60 * ${MINUTES:-90})) qemu-system-aarch64 -M virt -cpu max,pauth-impdef=on -smp 6 -m 8G -nic none -display none -monitor none -serial stdio -no-reboot \
    -kernel "$new/vmlinuz.gz" -initrd "$new/initrd" -append "console=ttyAMA0 quiet panic=-1 lsm=landlock,yama,apparmor" < /dev/null | tee "$work/log" | tr -d '\r'
grep -q '^== status 0' "$work/log"
