#!/usr/bin/env bash
# Copyright 2026 the Hird Authors
# SPDX-License-Identifier: Apache-2.0 OR MIT
set -euo pipefail

name=${1:-}
if [[ ! $name =~ ^[a-z][a-z0-9_]*$ ]]; then
  echo "usage: $0 <integration> [hird run options]" >&2
  exit 2
fi
shift

# Hirð loads sibling modules. Stage the sources together and keep the caller's
# working directory for workspace discovery and relative audit paths.
root=$(cd "$(dirname "$0")/.." && pwd)
src=$(mktemp -d)
trap 'rm -rf "$src"' EXIT
cp "$root/demo/$name/main.hird" "$src/"
case "$name" in
  runs|assess)
    cp "$root/integrations/openai/"{openai,pricing}.{hird,erl} "$src/"
    if [[ $name == runs ]]; then
      cp "$root/integrations/runs/runs".{hird,erl} "$src/"
    else
      cp "$root/demo/assess/evidence.erl" "$src/"
    fi
    ;;
  *) cp "$root/integrations/$name/$name".{hird,erl} "$src/" ;;
esac
hird run "$src" "$@"
