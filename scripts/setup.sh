#!/bin/sh
# One-time setup after cloning.
set -e
cd "$(dirname "$0")/.."
git config core.hooksPath .githooks
echo "git hooks enabled"
