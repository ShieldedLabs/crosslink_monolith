#!/usr/bin/env bash
set -euo pipefail

MONOLITH_REMOTE='origin'
MONOLITH_BRANCH='main'
BOOK_REMOTE='crosslink_book-upstream'
BOOK_BRANCH='code'
BOOK_PREFIX='crosslink_book'
DEFAULT_COMMIT_MESSAGE='Sync crosslink book changes from monolith'

function die
{
  echo "error: $*" >&2
  exit 1
}

repo_root="$(git rev-parse --show-toplevel 2> /dev/null)" \
  || die 'run this script from inside the crosslink_monolith repository'
cd "$repo_root"

current_branch="$(git branch --show-current)"
[[ "$current_branch" == "$MONOLITH_BRANCH" ]] \
  || die "expected branch '$MONOLITH_BRANCH', found '${current_branch:-detached HEAD}'"

git remote get-url "$MONOLITH_REMOTE" > /dev/null \
  || die "missing Git remote '$MONOLITH_REMOTE'"
git remote get-url "$BOOK_REMOTE" > /dev/null \
  || die "missing Git remote '$BOOK_REMOTE'"
[[ -d "$BOOK_PREFIX" ]] \
  || die "missing subtree directory '$BOOK_PREFIX'"
[[ -f "$repo_root/subtree" ]] \
  || die "missing shared subtree tool at '$repo_root/subtree'"

# A merge refuses a dirty index, so staged changes outside the subtree must be
# committed or unstaged first. Unstaged edits outside the subtree, often other
# agents' work in progress, are left alone: no step stashes or commits them, and
# a merge that would overwrite one stops before it changes anything.
git diff --cached --quiet -- . ":(exclude)$BOOK_PREFIX" \
  || die "commit or unstage staged changes outside '$BOOK_PREFIX' first"

commit_message="${*:-$DEFAULT_COMMIT_MESSAGE}"

echo "Synchronizing $MONOLITH_REMOTE/$MONOLITH_BRANCH with merge semantics..."
git pull --no-rebase "$MONOLITH_REMOTE" "$MONOLITH_BRANCH"

if [[ -n "$(git status --porcelain=v1 --untracked-files=all -- "$BOOK_PREFIX")" ]]
then
  echo "Committing local changes beneath $BOOK_PREFIX/..."
  git add -- "$BOOK_PREFIX"
  git commit -m "$commit_message" -- "$BOOK_PREFIX"
else
  echo "No uncommitted changes beneath $BOOK_PREFIX; skipping local commit."
fi

git diff --quiet -- "$BOOK_PREFIX" \
  || die 'tracked worktree changes remain after the book commit'
git diff --cached --quiet \
  || die 'staged changes remain after the book commit'

# This is `git subtree pull --squash` without its demand for a clean worktree:
# the same squash commit, parented on the previous one, merged the same way.
echo "Pulling $BOOK_REMOTE/$BOOK_BRANCH into $BOOK_PREFIX/..."
git fetch "$BOOK_REMOTE" "$BOOK_BRANCH"
book_new="$(git rev-parse FETCH_HEAD)"
squash_old="$(git log -1 --format=%H --grep="^git-subtree-dir: $BOOK_PREFIX/*\$" HEAD)"
[[ -n "$squash_old" ]] \
  || die "no squash commit for '$BOOK_PREFIX' in HEAD's history"
book_old="$(git log -1 --format=%B "$squash_old" | sed -n 's/^git-subtree-split: //p')"
if [[ "$book_old" == "$book_new" ]]
then
  echo "Subtree is already at commit $book_new."
else
  squash_new="$({
    echo "Squashed '$BOOK_PREFIX/' changes from $(git rev-parse --short "$book_old")..$(git rev-parse --short "$book_new")"
    echo
    git log --no-merges --format='%h %s' "$book_old..$book_new" 2> /dev/null || true
    echo
    echo "git-subtree-dir: $BOOK_PREFIX"
    echo "git-subtree-split: $book_new"
  } | git commit-tree "$book_new^{tree}" -p "$squash_old")"
  git merge --no-ff -Xsubtree="$BOOK_PREFIX" -m "Merge commit '$squash_new'" "$squash_new"
fi

echo "Pushing $BOOK_PREFIX/... to $BOOK_REMOTE/$BOOK_BRANCH..."
bash "$repo_root/subtree" push "$BOOK_PREFIX" "$BOOK_BRANCH"

echo "Pushing monolith history to $MONOLITH_REMOTE/$MONOLITH_BRANCH..."
if ! git push "$MONOLITH_REMOTE" "$MONOLITH_BRANCH"
then
  echo 'The monolith remote advanced during synchronization; merging it once and retrying...'
  git pull --no-rebase "$MONOLITH_REMOTE" "$MONOLITH_BRANCH"
  git push "$MONOLITH_REMOTE" "$MONOLITH_BRANCH"
fi

echo 'Crosslink book and monolith synchronization complete.'
