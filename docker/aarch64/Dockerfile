# What docker/Dockerfile's image needs besides to build ruffle-pogue for ARM64 (scripts/build.sh --aarch64). The libraries are only looked
# at while building; Mesa's among them is for tests/aarch64.sh.
FROM ruffle-pogue-build
RUN dpkg --add-architecture arm64 \
 && sed -i 's/^deb http/deb [arch=amd64] http/' /etc/apt/sources.list \
 && printf 'deb [arch=arm64] http://ports.ubuntu.com/ubuntu-ports %s main universe\n' jammy jammy-updates jammy-security > /etc/apt/sources.list.d/arm64.list \
 && apt-get update && apt-get install -y --no-install-recommends \
    gcc-aarch64-linux-gnu g++-aarch64-linux-gnu \
    libasound2-dev:arm64 libpulse-dev:arm64 libpipewire-0.3-dev:arm64 libudev-dev:arm64 libdbus-1-dev:arm64 \
    libdrm-dev:arm64 libegl1-mesa-dev:arm64 libgbm-dev:arm64 libgl1-mesa-dev:arm64 libgl1-mesa-dri:arm64 mesa-vulkan-drivers:arm64 fonts-liberation \
    libwayland-dev:arm64 libdecor-0-dev:arm64 libxkbcommon-dev:arm64 \
    libx11-dev:arm64 libxcursor-dev:arm64 libxext-dev:arm64 libxfixes-dev:arm64 libxi-dev:arm64 libxrandr-dev:arm64 libxss-dev:arm64 libxtst-dev:arm64 \
 && rm -rf /var/lib/apt/lists/* \
 && rustup target add aarch64-unknown-linux-gnu && chmod -R a+rX /opt
