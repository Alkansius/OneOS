# OneOS development & build environment (Alpine Linux 3.25 / musl)
FROM docker.io/library/alpine:3.25

RUN printf '%s\n' \
    'https://cdn.alpinelinux.org/v3.25/main' \
    'https://cdn.alpinelinux.org/v3.25/community' \
    > /etc/apk/repositories

RUN apk update && apk add --no-cache \
    bash \
    coreutils \
    git \
    build-base \
    pkgconf \
    meson \
    samurai \
    scdoc \
    ccache \
    wayland-dev \
    wayland-protocols \
    wlroots0.20-dev \
    xwayland-dev \
    cairo-dev \
    glib-dev \
    libinput-dev \
    libsfdo-dev \
    librsvg-dev \
    libxml2-dev \
    pango-dev \
    pixman-dev \
    libxkbcommon-dev \
    libdrm-dev \
    mesa-dev \
    eudev-dev \
    libseat-dev \
    dbus-dev \
    fontconfig-dev \
    rust \
    cargo \
    rustfmt \
    rust-clippy \
    gtk4.0-dev \
    libadwaita-dev \
    gtk4-layer-shell-dev \
    mesa-dri-gallium \
    mesa-egl \
    mesa-vulkan-swrast \
    mesa-vulkan-intel \
    mesa-vulkan-ati \
    xwayland \
    font-inter \
    font-dejavu \
    font-jetbrains-mono \
    ca-certificates \
    dbus-x11 \
    ptyxis \
    gnome-text-editor \
    gnome-calendar \
    gnome-clocks \
    gnome-disk-utility \
    baobab \
    showtime \
    loupe \
    papers \
    snapshot \
    curl \
    htop \
    amberol \
    gst-plugins-good \
    gst-plugins-bad \
    gst-plugins-ugly \
    gst-libav \
    nautilus \
    file-roller \
    glycin-thumbnailer \
    glycin-heif \
    glycin-jxl \
    ffmpegthumbnailer \
    bubblewrap \
    gvfs \
    gvfs-fuse \
    gvfs-mtp \
    gvfs-gphoto2 \
    gvfs-smb \
    udiskie \
    chromium \
    libva \
    libva-utils \
    intel-media-driver \
    mesa-va-gallium \
    ffmpeg-libs \
    flatpak \
    gnome-software \
    gnome-software-plugin-flatpak \
    polkit-gnome \
    gnome-keyring \
    grim \
    wlr-randr

RUN mkdir -p /cache/cargo /cache/target /cache/ccache /workspace /run/host-user \
    && chmod -R 1777 /cache /run/host-user

RUN mkdir -p /etc/chromium/policies/managed \
    && ln -sfn /workspace/config/chromium/chromium.conf /etc/chromium/chromium.conf \
    && ln -sfn /workspace/config/chromium/policies.json /etc/chromium/policies/managed/oneos.json

ENV LANG=en_US.UTF-8 \
    MUSL_LOCPATH=/usr/share/i18n/locales/musl \
    LIBSEAT_BACKEND=logind \
    RUST_MIN_STACK=8388608 \
    CARGO_HOME=/cache/cargo \
    CARGO_TARGET_DIR=/cache/target \
    CCACHE_DIR=/cache/ccache \
    XDG_CONFIG_HOME=/workspace/config \
    XDG_DATA_DIRS=/var/lib/flatpak/exports/share:/workspace/share:/workspace/build/share:/usr/local/share:/usr/share \
    XDG_CURRENT_DESKTOP=OneOS:wlroots

WORKDIR /workspace
CMD ["/bin/bash"]
