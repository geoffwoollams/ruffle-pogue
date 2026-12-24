# A small ARM64 Linux with a kernel of its own, for tests/aarch64.sh to start in an emulated computer
FROM --platform=linux/arm64 ubuntu:22.04
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends python3-minimal fonts-liberation \
    mesa-vulkan-drivers libegl-mesa0 libegl1 libgles2 libgl1-mesa-dri libgbm1 libwayland-client0 libx11-6 libxext6 libxcursor1 libxi6 libxrandr2 \
 && apt-get download linux-image-unsigned-5.15.0-25-generic && dpkg-deb -x linux-image-*.deb /kernel && mv /kernel/boot/vmlinuz-* /vmlinuz \
 && rm -rf /kernel ./*.deb /var/lib/apt/lists/* /usr/share/doc /usr/share/man /usr/share/locale
