# syntax=docker/dockerfile:1
#
# Accordion's container image (decision 27), built from a signed release's
# .deb, so the container runs the same program as other installs.
#
# The build context is a folder with the release's two .deb files,
# SHA256SUMS, and SHA256SUMS.sig, plus release-key.pem copied from this
# repo, never from the release. scripts/build-image.sh puts it together.
#
#   docker buildx build --platform linux/amd64,linux/arm64 \
#       --build-arg VERSION=0.8.2 -f packaging/container/Dockerfile <context>

FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979

ARG VERSION
ARG TARGETARCH

# The release's files are mounted for this step only, so neither .deb stays
# in a layer. Nothing is installed until the signature and the checksum
# pass.
RUN --mount=type=bind,target=/release <<EOF
set -eu
test -n "$VERSION" || { echo "Set VERSION, such as --build-arg VERSION=0.8.2." >&2; exit 1; }
deb="accordion_${VERSION}_${TARGETARCH}.deb"
export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y --no-install-recommends openssl ca-certificates
openssl pkeyutl -verify -pubin -inkey /release/release-key.pem -rawin \
    -in /release/SHA256SUMS -sigfile /release/SHA256SUMS.sig
(cd /release && grep " ${deb}\$" SHA256SUMS | sha256sum --check --strict)
cp "/release/$deb" /tmp/
# The package's own dependencies, then each program it recommends, but not
# what those recommend in turn, such as systemd's or LibreOffice's extras.
apt-get install -y --no-install-recommends "/tmp/$deb"
apt-get install -y --no-install-recommends \
    $(dpkg-deb -f "/tmp/$deb" Recommends | tr -d ',' | tr -s ' ' '\n')
rm "/tmp/$deb"
apt-get clean
rm -rf /var/lib/apt/lists/* /var/log/apt /var/log/dpkg.log
EOF

COPY --chmod=0755 start /usr/lib/accordion/start

# The data folder, mounted from the host. The worker service's socket is in
# a folder both containers mount.
ENV ACCORDION_DATA_DIR=/var/lib/accordion \
    ACCORDION_RESTIC=/usr/lib/accordion/restic \
    ACCORDION_WORKERS=/run/accordion/workers.sock

ENTRYPOINT ["/usr/lib/accordion/start"]
CMD ["server"]

LABEL org.opencontainers.image.title="Accordion" \
      org.opencontainers.image.description="Self-hosted Drive, Docs, Mail, and Notes" \
      org.opencontainers.image.source="https://github.com/accordion-suite/accordion" \
      org.opencontainers.image.licenses="AGPL-3.0-or-later" \
      org.opencontainers.image.version="${VERSION}"
