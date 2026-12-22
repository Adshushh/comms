#!/usr/bin/env bash
# Deploy the latest `main` from GitHub on this server.
#
# GitHub Actions runs this through a locked-down SSH key: the server's
# authorized_keys forces this script for that key, whatever command the
# caller asks for. The script reads no input, and the code always comes from
# GitHub's `main`, so the key can't make the server run anything else.
#
# Safe to run by hand too:  ~/squack/deploy/deploy.sh

set -euo pipefail

# Everything is inside a function, so bash reads the whole script before
# running any of it. Otherwise `git reset` below could change this very file
# while bash is still reading it.
main() {
  cd "$(dirname "$0")/.."

  # Only one deploy at a time; a second one arriving meanwhile just stops.
  exec 9>/tmp/squack-deploy.lock
  if ! flock -n 9; then
    echo "Another deploy is running, nothing to do."
    return 0
  fi

  git fetch --quiet origin main
  local target
  target=$(git rev-parse origin/main)

  # Already running this commit (a repeated or spammed trigger): do nothing.
  # The commit is recorded only after a deploy succeeds, so a failed one is retried.
  local done_file="$HOME/.squack-deployed"
  if [ -f "$done_file" ] && [ "$(cat "$done_file")" = "$target" ]; then
    echo "Already on ${target:0:7}, nothing to do."
    return 0
  fi

  echo "Deploying ${target:0:7}…"
  # Make the files match GitHub exactly. Untracked files such as .env stay.
  git reset --hard --quiet "$target"
  docker compose up -d --build --remove-orphans

  # coturn reads deploy/turnserver.conf only when it starts, and compose
  # doesn't restart a container for a changed mounted file: do it here when
  # the file changed (and only where coturn runs, i.e. the turn profile).
  local conf_hash conf_file="$HOME/.squack-turnconf"
  conf_hash=$(sha256sum deploy/turnserver.conf | cut -d' ' -f1)
  if [ -n "$(docker compose ps -q turn)" ] &&
    [ "$(cat "$conf_file" 2>/dev/null)" != "$conf_hash" ]; then
    echo "TURN settings changed, restarting coturn…"
    docker compose restart turn
  fi
  echo "$conf_hash" >"$conf_file"

  # Delete images the new build replaced, so the 20 GB disk doesn't fill up.
  docker image prune -f >/dev/null

  echo "$target" >"$done_file"
  echo "Deployed ${target:0:7}."
}

main "$@"
exit
