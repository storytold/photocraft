# syntax=docker/dockerfile:1
# Community-maintained self-hosting recipe (see packaging/web/README.md#docker); the official
# web build is the `web` job in .github/workflows/release.yml (packaging/web/package.sh).
#
# Base images are Docker Hardened Images, pinned by digest: run `docker login dhi.io` (a Docker
# Hub account) before building. The Rust image has no rustup, so rust-toolchain.toml is not read
# here: keep its release the same Rust minor as `channel` there when either is bumped.
ARG RUST_IMAGE=dhi.io/rust:1.100.1-debian13-dev@sha256:72a5ddba2c2266242d11ba4d7e44896ab85e70bdf5b609a8e06115ab99aabf3c
ARG NGINX_IMAGE=dhi.io/nginx:1.30.9-debian13@sha256:fc7db77186b4cc03ca7e64a5aa92209f5c0708b73485f975677f4c72eec46ce5
ARG BUSYBOX_IMAGE=dhi.io/busybox:1.37-debian13@sha256:698d1bbb59b87b891049b749b72cc7bc02d7b9a4741a3d4457da53be4e408067

FROM ${RUST_IMAGE} AS builder
# Must match `TRUNK_VERSION` in the `web` job of .github/workflows/release.yml.
ARG TRUNK_VERSION=0.21.14
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl gzip \
    && rm -rf /var/lib/apt/lists/*
# Without rustup, the wasm32 standard library of this rustc comes from the Rust release server.
RUN set -eu; \
    sysroot="$(rustc --print sysroot)"; \
    std="rust-std-$(rustc --version | cut -d' ' -f2)-wasm32-unknown-unknown"; \
    cd /tmp; \
    curl --proto '=https' -fsSL --retry 3 -A Photocraft-dev "https://static.rust-lang.org/dist/$std.tar.gz" -o "$std.tar.gz"; \
    curl --proto '=https' -fsSL --retry 3 -A Photocraft-dev "https://static.rust-lang.org/dist/$std.tar.gz.sha256" -o "$std.tar.gz.sha256"; \
    sha256sum -c "$std.tar.gz.sha256"; \
    tar -xzf "$std.tar.gz" --strip-components=2 -C "$sysroot" "$std/rust-std-wasm32-unknown-unknown/lib"; \
    rm "$std.tar.gz" "$std.tar.gz.sha256"; \
    test -d "$sysroot/lib/rustlib/wasm32-unknown-unknown/lib"
RUN set -eu; \
    case "$(uname -m)" in \
        x86_64) arch=x86_64 ;; \
        aarch64) arch=aarch64 ;; \
        *) echo 'The web builder supports amd64 and arm64' >&2; exit 1 ;; \
    esac; \
    asset="trunk-${arch}-unknown-linux-musl.tar.gz"; \
    url="https://github.com/trunk-rs/trunk/releases/download/v${TRUNK_VERSION}"; \
    cd /tmp; \
    curl --proto '=https' -fsSL --retry 3 -A Photocraft-dev "$url/$asset" -o "$asset"; \
    curl --proto '=https' -fsSL --retry 3 -A Photocraft-dev "$url/$asset.sha256" -o "$asset.sha256"; \
    printf '%s  %s\n' "$(cat "$asset.sha256")" "$asset" | sha256sum -c -; \
    tar -xzf "$asset" -C /usr/local/bin trunk; \
    rm "$asset" "$asset.sha256"; \
    trunk --version

WORKDIR /src
# The interface translations at the commit in craft-i18n.rev (crates/ui-egui/build.rs), as CI and
# releases embed them; without them the build would be English only.
COPY craft-i18n.rev ./
RUN set -eu; \
    rev="$(tr -d '[:space:]' < craft-i18n.rev)"; \
    mkdir -p /opt/craft-i18n; \
    curl --proto '=https' -fsSL --retry 3 -A Photocraft-dev "https://codeload.github.com/storytold/craft-i18n/tar.gz/$rev" \
        | tar -xz --strip-components=1 -C /opt/craft-i18n; \
    test -d /opt/craft-i18n/locales
ENV CRAFT_I18N_DIR=/opt/craft-i18n CRAFT_I18N_REQUIRED=1
COPY . .
WORKDIR /src/apps/photocraft-web
# Docker serving has no static-host per-file size cap. Thin LTO uses less build
# memory than the release zip's fat LTO; retain the profile's other optimizations.
ARG CARGO_PROFILE_WASM_RELEASE_LTO=thin
ARG CARGO_BUILD_JOBS=1
# Optional build provenance shown in About and `--version` (crates/engine-core/src/build_info.rs).
# .git is not in the build context, so pass it in, e.g.
#   --build-arg PHOTOCRAFT_BUILD_SHA=$(git rev-parse HEAD) --build-arg PHOTOCRAFT_BUILD_DATE=$(date -u +%F)
# Left empty, the build reports itself as a dev build.
ARG PHOTOCRAFT_BUILD_SHA=
ARG PHOTOCRAFT_BUILD_DATE=
# index.html selects the wasm-release profile, HEIF support and wasm-opt -Oz.
RUN --mount=type=cache,target=/root/.cargo/registry \
    --mount=type=cache,target=/src/target \
    --mount=type=cache,target=/root/.cache/trunk \
    trunk build --release --locked \
    && test -s /src/dist/web/index.html \
    && gzip -9 -k /src/dist/web/*.wasm /src/dist/web/*.js /src/dist/web/index.html

FROM ${BUSYBOX_IMAGE} AS busybox

# No shell and no package manager in this image: nothing may RUN in this stage.
FROM ${NGINX_IMAGE} AS runtime
COPY packaging/web/nginx.conf /etc/nginx/nginx.conf
COPY --from=builder /src/dist/web/ /usr/share/nginx/html/
COPY LICENSE-MIT LICENSE-APACHE NOTICE ATTRIBUTION.md /usr/share/nginx/html/
COPY assets/fonts/OFL-*.txt assets/icons/LICENSE-*.txt assets/dict/LICENSE-*.txt /usr/share/nginx/html/licenses/
# The health check's wget: busybox runs the applet its file is named after.
COPY --from=busybox /usr/bin/busybox /usr/local/bin/wget
# The image's `nginx` user.
USER 65532:65532
EXPOSE 8080
# Bypass the stock entrypoint: this configuration needs no runtime rewriting.
ENTRYPOINT []
CMD ["nginx", "-g", "daemon off;"]
HEALTHCHECK --interval=30s --timeout=3s --start-period=5s --retries=3 \
    CMD ["wget", "-q", "-O", "/dev/null", "http://127.0.0.1:8080/healthz"]
