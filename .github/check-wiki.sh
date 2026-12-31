#!/usr/bin/env bash
set -euo pipefail

wiki=$(mktemp -d)
trap 'rm -rf "$wiki"' EXIT
git -c 'credential.helper=!gh auth git-credential' clone --quiet --depth 1 \
    "https://github.com/$GITHUB_REPOSITORY.wiki.git" "$wiki"
cargo xtask docs check --wiki "$wiki"
