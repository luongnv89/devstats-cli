#!/bin/sh
# scripts/run.sh: run devstats once without installing it.
#
#   curl -fsSL https://raw.githubusercontent.com/luongnv89/devstats-cli/main/scripts/run.sh | sh -s -- openai
#
# Downloads the prebuilt release binary for this OS/CPU into a temp dir,
# verifies it against the release's SHA256SUMS, runs it with your arguments in
# your current directory (so --html files land here), then deletes it.
# DEVSTATS_VERSION=v0.4.0 pins a release; the default is the latest one.
# The whole body is a function called on the last line, so a cut-off download
# runs nothing.
set -eu

REPO="luongnv89/devstats-cli"

die() {
  echo "devstats-run: $*" >&2
  exit 1
}

detect_target() {
  os=$(uname -s)
  arch=$(uname -m)
  case "$arch" in
    x86_64 | amd64) arch=x86_64 ;;
    arm64 | aarch64) arch=aarch64 ;;
    *) die "no prebuilt binary for CPU '$arch'; install with: cargo install --git https://github.com/$REPO" ;;
  esac
  case "$os" in
    Darwin) echo "$arch-apple-darwin" ;;
    Linux)
      if ldd --version 2>&1 | grep -qi musl; then
        die "no prebuilt binary for musl (Alpine) Linux; install with: cargo install --git https://github.com/$REPO"
      fi
      echo "$arch-unknown-linux-gnu"
      ;;
    *) die "no prebuilt binary for '$os' (on Windows, download the .zip from https://github.com/$REPO/releases)" ;;
  esac
}

sha256_check() {
  # $1: a SHA256SUMS line; run in the directory holding the file it names.
  if command -v sha256sum >/dev/null 2>&1; then
    echo "$1" | sha256sum -c - >/dev/null
  elif command -v shasum >/dev/null 2>&1; then
    echo "$1" | shasum -a 256 -c - >/dev/null
  else
    die "need sha256sum or shasum to verify the download"
  fi
}

main() {
  command -v curl >/dev/null 2>&1 || die "curl is required"
  command -v tar >/dev/null 2>&1 || die "tar is required"

  target=$(detect_target)

  tag="${DEVSTATS_VERSION:-}"
  if [ -z "$tag" ]; then
    # Follow the /releases/latest redirect rather than calling the API, which
    # would spend the same unauthenticated quota devstats itself needs.
    url=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/$REPO/releases/latest") \
      || die "could not reach github.com to find the latest release"
    tag=${url##*/}
    case "$tag" in
      v*) ;;
      *) die "could not resolve the latest release (got '$url'); set DEVSTATS_VERSION=vX.Y.Z" ;;
    esac
  fi

  asset="devstats-$tag-$target.tar.gz"
  base="https://github.com/$REPO/releases/download/$tag"

  tmp=$(mktemp -d 2>/dev/null || mktemp -d -t devstats)
  trap 'rm -rf "$tmp"' EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM

  echo "devstats-run: fetching devstats $tag ($target)" >&2
  curl -fsSL -o "$tmp/$asset" "$base/$asset" || die "download failed: $base/$asset"
  curl -fsSL -o "$tmp/SHA256SUMS" "$base/SHA256SUMS" || die "download failed: $base/SHA256SUMS"

  line=$(grep "  $asset\$" "$tmp/SHA256SUMS") || die "$asset is not listed in SHA256SUMS"
  (cd "$tmp" && sha256_check "$line") || die "checksum mismatch for $asset; refusing to run it"

  tar -xzf "$tmp/$asset" -C "$tmp"
  bin="$tmp/devstats-$tag-$target/devstats"
  [ -x "$bin" ] || die "archive did not contain devstats-$tag-$target/devstats"

  # Not exec: the EXIT trap must still run to delete the temp dir.
  status=0
  "$bin" "$@" || status=$?
  exit "$status"
}

main "$@"
