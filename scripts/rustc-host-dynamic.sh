#!/bin/sh
rustc="$1"
shift
for arg in "$@"; do
  case "$arg" in
    --target|--target=*) exec "$rustc" "$@" ;;
  esac
done
exec "$rustc" -C target-feature=-crt-static "$@"
