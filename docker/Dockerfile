# The official Korr image, ghcr.io/refkinscallv/korr, built by
# .github/workflows/release.yml from the static (musl) release binaries.
#
#   docker run --rm ghcr.io/refkinscallv/korr version
#   docker run --rm -v "$PWD:/app" -p 8080:8080 ghcr.io/refkinscallv/korr main.krr
#
# Your own app on top of it:
#
#   FROM ghcr.io/refkinscallv/korr:0.13
#   COPY . /app
#   CMD ["main.krr"]
#
# Alpine keeps the image small while still having a shell and CA certificates
# (the base image already contains them, so nothing is installed here).
FROM alpine:3.20

ARG TARGETARCH
COPY korr-${TARGETARCH} /usr/local/bin/korr
# /app, writable by the unprivileged user (no RUN step, so building the arm64
# image needs no emulation)
COPY --chown=65534:65534 app /app

# run as "nobody", not root
USER 65534:65534
WORKDIR /app
ENV IN_DOCKER=1
EXPOSE 8080
ENTRYPOINT ["korr"]
CMD ["help"]

LABEL org.opencontainers.image.source="https://github.com/refkinscallv/korr" \
      org.opencontainers.image.description="The Korr programming language: web backends and CLI tools, safe by default" \
      org.opencontainers.image.licenses="MIT"
