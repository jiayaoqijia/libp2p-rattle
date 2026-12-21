#!/bin/sh
# Copies the sources to the machine that proves them, into ~/libp2p/src there:
#
#     tools/sync.sh HOST
cd "$(dirname "$0")/.." || exit 1
exec rsync -a --delete --exclude target --exclude .git --exclude 'bazel-*' \
    --exclude MODULE.bazel.lock --exclude .claude/worktrees ./ "${1:?usage: tools/sync.sh HOST}":libp2p/src/
