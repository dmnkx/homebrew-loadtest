#!/usr/bin/env bash
# Cargo.toml 의 version 으로 태그를 만들어 푸시하고, Formula 의 url/sha256 을 그 태그로 갱신해 푸시한다.
set -euo pipefail
cd "$(dirname "$0")/.."

ver=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
tag="v$ver"
repo=dmnkx/homebrew-loadtest
formula=Formula/loadtest.rb

[ -z "$(git status --porcelain)" ] || { echo "작업 트리가 깨끗하지 않습니다" >&2; exit 1; }
git rev-parse -q --verify "refs/tags/$tag" >/dev/null && { echo "$tag 태그가 이미 있습니다 (Cargo.toml version 을 올리세요)" >&2; exit 1; }

cargo test --quiet
git tag "$tag"
git push origin "$tag"

url="https://github.com/$repo/archive/refs/tags/$tag.tar.gz"
sha=$(curl -fsSL --retry 5 --retry-all-errors "$url" | sha256sum | cut -d' ' -f1)

sed -i -e "s|^  url \".*\"|  url \"$url\"|" -e "s|^  sha256 \".*\"|  sha256 \"$sha\"|" "$formula"
git commit -qm "loadtest $ver" -- "$formula"
git push origin HEAD
echo "배포 완료: $tag ($sha)"
