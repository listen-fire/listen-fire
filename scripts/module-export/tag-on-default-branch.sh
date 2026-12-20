#!/usr/bin/env bash
# Stops unless this GitHub Actions run comes from a tag whose commit is on the
# default branch, so a tag pushed by mistake on a commit nobody merged (a
# pull request checked out locally, say) publishes nothing. publish.yml runs it
# first in each job, and scripts/publish-module.sh runs it in GitHub Actions.
#
#   GITHUB_REF_TYPE=tag GITHUB_REF_NAME=<tag> GITHUB_SHA=<commit> DEFAULT_BRANCH=main scripts/tag-on-default-branch.sh
#
# The checkout must hold the default branch as origin/<default branch>:
# actions/checkout with fetch-depth: 0 fetches it.
set -euo pipefail

ref_type="${GITHUB_REF_TYPE:-}"
ref_name="${GITHUB_REF_NAME:-}"
[ "$ref_type" = tag ] || { echo "Expected a run from a tag, such as airtable-v0.14.0; found a run from the ${ref_type:-unknown ref type} $ref_name. Publish from a tag." >&2; exit 1; }
branch="${DEFAULT_BRANCH:-}"
[ -n "$branch" ] || { echo "Expected DEFAULT_BRANCH to name the repository's default branch; found it unset." >&2; exit 1; }
commit="$(git rev-parse --verify --quiet "${GITHUB_SHA:-}^{commit}")" || { echo "Expected GITHUB_SHA to name a commit in this checkout; found \"${GITHUB_SHA:-}\"." >&2; exit 1; }
head="$(git rev-parse --verify --quiet "refs/remotes/origin/$branch^{commit}")" || { echo "Expected this checkout to hold origin/$branch; found no such branch. Check out with fetch-depth: 0." >&2; exit 1; }
git merge-base --is-ancestor "$commit" "$head" || {
  echo "Expected the tag $ref_name to be on a commit of $branch; found $commit, which origin/$branch ($head) does not contain. Merge the change into $branch, then tag a commit of $branch." >&2
  exit 1
}
echo "The tag $ref_name is on $commit, a commit of $branch."
