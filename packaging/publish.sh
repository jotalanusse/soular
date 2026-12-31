#!/usr/bin/env bash
set -euo pipefail

[[ $GITHUB_EVENT_NAME == push && $GITHUB_REF == refs/heads/main ]]
[[ $GITHUB_REPOSITORY == jotalanusse/soular && $GITHUB_SHA == "$(git rev-parse HEAD)" ]]
[[ $SOULAR_VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
tag="v$SOULAR_VERSION"
repo="repos/$GITHUB_REPOSITORY"
if git show-ref --verify --quiet "refs/tags/$tag"; then
    [[ $(git rev-parse "$tag^{commit}") == "$GITHUB_SHA" ]] || exit 1
fi

existing=$(gh api --paginate "$repo/releases?per_page=100" --jq ".[] | select(.tag_name == \"$tag\") | {draft, target_commitish}")
files=(dist/*)
if [[ -n $existing ]]; then
    jq -e --arg sha "$GITHUB_SHA" '.target_commitish == $sha' <<< "$existing" >/dev/null
    if [[ $(jq -r .draft <<< "$existing") == false ]]; then
        echo "Already published $tag"
        exit 0
    fi
    gh release upload "$tag" "${files[@]}" --clobber
else
    gh release create "$tag" "${files[@]}" --target "$GITHUB_SHA" --draft --title "Soular $SOULAR_VERSION" --generate-notes
fi

release=$(gh release view "$tag" --json databaseId --jq .databaseId)
assets=$(gh api "$repo/releases/$release")
jq -e --argjson count "${#files[@]}" '.assets | length == $count' <<< "$assets" >/dev/null
for path in "${files[@]}"; do
    digest="sha256:$(sha256sum "$path" | cut -d' ' -f1)"
    jq -e --arg name "${path##*/}" --arg digest "$digest" \
        '.assets | any(.name == $name and .digest == $digest)' <<< "$assets" >/dev/null
done

latest=false
main=$(gh api "$repo/commits/main" --jq '.sha')
[[ $main =~ ^[0-9a-f]{40}$ ]]
if [[ $main == "$GITHUB_SHA" ]]; then
    latest=true
fi
gh release edit "$tag" --draft=false --latest="$latest"
