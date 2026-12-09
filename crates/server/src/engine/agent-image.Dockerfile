# The image SmithAgents builds for agents that work in a container. The
# daemon sends this text on the standard input of `docker build -t`, with
# the image's name (BUILT_IMAGE) and no context. A change to it raises the
# number in that name and the hash its test pins.
FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0

RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl git \
 && rm -rf /var/lib/apt/lists/*

# mise, a fixed release, checked against its published SHA-256.
RUN set -eu; \
    arch="$(dpkg --print-architecture)"; \
    case "$arch" in \
      amd64) target=x64; sum=144e9d71401f86e975375a1b466e8ee419f2e0c3f7a5d5d217e436545e1cc624 ;; \
      arm64) target=arm64; sum=6a229559d0f862ab0d336bea6878fe969b4833c3ee334506fb1c9b20c65365c6 ;; \
      *) echo "no mise release for $arch" >&2; exit 1 ;; \
    esac; \
    curl -fsSL -o /usr/local/bin/mise \
      "https://github.com/jdx/mise/releases/download/v2026.12.5/mise-v2026.12.5-linux-$target"; \
    echo "$sum  /usr/local/bin/mise" | sha256sum -c -; \
    chmod 0755 /usr/local/bin/mise

# The agent program, through mise's own package, kept out of /home/agent
# (a volume), so the image's copy is the one that runs.
ENV MISE_DATA_DIR=/opt/mise \
    MISE_CONFIG_DIR=/opt/mise/config \
    MISE_CACHE_DIR=/opt/mise/cache \
    DISABLE_AUTOUPDATER=1
RUN MISE_YES=1 mise use --global claude@2.1.337 \
 && ln -s "$(mise which claude)" /usr/local/bin/claude \
 && claude --version

# The user every container runs as, and the folders its volumes copy.
RUN useradd --uid 1000 --user-group --create-home --home-dir /home/agent --shell /bin/sh agent \
 && mkdir /work \
 && chown 1000:1000 /work /home/agent
USER agent
WORKDIR /work
